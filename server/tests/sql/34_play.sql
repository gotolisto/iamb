-- Migration 25: Merino through Google Play. A confirmed purchase gives its account sync until it
-- ends; a token belongs to the account that claimed it first; the gate is the operator's switch
-- and closes `hello`; the sweep's call needs the secret; nobody but the server reads a token.
-- Times are moved on the rows instead of moving the clock.

do $$
declare
    now_ms bigint := iamb_private.now_ms();
    day    bigint := 86400000;
    ines   uuid;
    tom    uuid;
    r      jsonb;
    secret text := (select secret from iamb.play_config where id = 1);
begin
    perform iamb_test.new_user('ines');
    perform iamb_test.new_user('tom');
    ines := iamb_test.uid('ines');
    tom := iamb_test.uid('tom');

    -- Nothing changes until the operator closes the gate.
    perform iamb_test.ok(iamb_test.hello('ines') ->> 'error' is null, 'everybody syncs before the switch');
    perform iamb_private.sync_needs_plan(true);
    perform iamb_test.eq(iamb_test.hello('ines') ->> 'error', 'plan', 'after the switch, the default plan has no sync');
    perform iamb_test.eq(iamb_test.hello('tom') ->> 'error', 'plan', 'nor for Tom');

    -- Nobody but the server reads purchases or the sweep's secret; devices cannot record one.
    perform iamb_test.ok(not has_table_privilege('authenticated', 'iamb.play_purchase', 'SELECT')
                         and not has_table_privilege('service_role', 'iamb.play_purchase', 'SELECT')
                         and not has_table_privilege('authenticated', 'iamb.play_config', 'SELECT')
                         and not has_table_privilege('service_role', 'iamb.play_config', 'SELECT'),
                         'no device and not the service key reads tokens or the secret');
    perform iamb_test.ok(not has_function_privilege('authenticated',
                             'api_service.play_record(uuid, text, text, text, bigint, boolean)', 'EXECUTE'),
                         'a device cannot record a purchase');

    -- Ines's phone sends a token Google Play confirmed: Merino, and sync.
    r := api_service.play_record(ines, 'ines-token.AO-J1x_y', 'merino', 'SUBSCRIPTION_STATE_ACTIVE', now_ms + 30 * day, false);
    perform iamb_test.ok(r ->> 'error' is null and r ->> 'plan' = 'merino', 'recorded ' || r::text);
    perform iamb_test.eq((iamb_private.user_plan(ines)).id, 'merino', 'her plan is Merino');
    perform iamb_test.ok(iamb_test.hello('ines') ->> 'error' is null, 'Merino syncs');
    perform iamb_test.eq((select count(*) from iamb.subscription where external_ref = 'ines-token.AO-J1x_y'), 0::bigint,
                         'the subscription keeps no token');
    perform iamb_test.eq((select external_ref from iamb.subscription where user_id = ines and source = 'google_play'),
                         encode(sha256(convert_to('ines-token.AO-J1x_y', 'UTF8')), 'hex'), 'only its SHA-256');

    -- The same token from Tom's account: refused, and Tom still has no sync.
    r := api_service.play_record(tom, 'ines-token.AO-J1x_y', 'merino', 'SUBSCRIPTION_STATE_ACTIVE', now_ms + 30 * day, false);
    perform iamb_test.eq(r ->> 'error', 'taken', 'a token belongs to the account that claimed it first');
    perform iamb_test.eq(iamb_test.hello('tom') ->> 'error', 'plan', 'Tom gained nothing');
    perform iamb_test.eq((select user_id from iamb.play_purchase where token = 'ines-token.AO-J1x_y'), ines, 'still Ines''s');

    -- Nonsense is refused and writes nothing.
    perform iamb_test.eq(api_service.play_record(tom, 'a token', 'merino', 'SUBSCRIPTION_STATE_ACTIVE', now_ms + day, false) ->> 'error',
                         'invalid', 'a token with a space');
    perform iamb_test.eq(api_service.play_record(tom, 'tok', 'cashmere', 'SUBSCRIPTION_STATE_ACTIVE', now_ms + day, false) ->> 'error',
                         'invalid', 'another product');
    perform iamb_test.eq(api_service.play_record(tom, 'tok', 'merino', 'ACTIVE; drop', now_ms + day, false) ->> 'error',
                         'invalid', 'a state that is not Google''s');
    perform iamb_test.eq(api_service.play_record(null, 'never-claimed', 'merino', 'SUBSCRIPTION_STATE_ACTIVE', now_ms + day, false) ->> 'error',
                         'unknown', 'the sweep cannot give a token to anybody');
    perform iamb_test.eq((select count(*) from iamb.play_purchase), 1::bigint, 'nothing written');

    -- Cancelled: it does not renew, but runs to its expiry time.
    r := api_service.play_record(ines, 'ines-token.AO-J1x_y', 'merino', 'SUBSCRIPTION_STATE_CANCELED', now_ms + 2 * day, false);
    perform iamb_test.eq(r ->> 'plan', 'merino', 'cancelled, still paid for');
    perform iamb_test.ok(iamb_test.hello('ines') ->> 'error' is null, 'syncs until the end of what was paid for');
    -- The end passes with nobody checking: the plan ends by itself.
    update iamb.subscription set ends_at = now_ms - 1000 where user_id = ines;
    perform iamb_test.eq((iamb_private.user_plan(ines)).id, 'default-user', 'an ended subscription does not count');
    perform iamb_test.eq(iamb_test.hello('ines') ->> 'error', 'plan', 'and sync stops at the next round');

    -- On hold (a failed payment): no sync. Then she resubscribes with a new token.
    r := api_service.play_record(ines, 'ines-token.AO-J1x_y', 'merino', 'SUBSCRIPTION_STATE_ON_HOLD', now_ms - day, false);
    perform iamb_test.ok(r ->> 'error' is null and r -> 'plan' = 'null'::jsonb, 'on hold gives nothing ' || r::text);
    r := api_service.play_record(ines, 'ines-new-token', 'merino', 'SUBSCRIPTION_STATE_ACTIVE', now_ms + 365 * day, false);
    perform iamb_test.eq(r ->> 'plan', 'merino', 'the new purchase');
    perform iamb_test.eq((select count(*) from iamb.subscription where user_id = ines and status = 'active'), 1::bigint,
                         'one active subscription');
    perform iamb_test.ok(iamb_test.hello('ines') ->> 'error' is null, 'syncs again');
    -- The old token, checked again, stays cancelled and does not disturb the new one.
    r := api_service.play_record(ines, 'ines-token.AO-J1x_y', 'merino', 'SUBSCRIPTION_STATE_EXPIRED', now_ms - day, false);
    perform iamb_test.eq((iamb_private.user_plan(ines)).id, 'merino', 'the new purchase still counts');

    -- The sweep: the secret first; then the purchases near their end or long unchecked.
    perform iamb_test.eq(api_service.play_due('wrong', 10) ->> 'error', 'forbidden', 'a wrong secret');
    perform iamb_test.eq(api_service.play_due(null, 10) ->> 'error', 'forbidden', 'no secret');
    perform iamb_test.eq(jsonb_array_length(api_service.play_due(secret, 10) -> 'due'), 0, 'everything was just checked');
    update iamb.play_purchase set checked_at = now_ms - 8 * day where user_id = ines;
    r := api_service.play_due(secret, 10);
    perform iamb_test.ok(r -> 'due' = '["ines-new-token", "ines-token.AO-J1x_y"]'::jsonb,
                         'a week unchecked, and one that ended a day ago: ' || r::text);
    perform iamb_test.eq(jsonb_array_length(api_service.play_due(secret, 10) -> 'due'), 0, 'handed out once');
    update iamb.play_purchase set checked_at = now_ms - 8 * day, expires_at = now_ms - 40 * day
    where token = 'ines-token.AO-J1x_y';
    perform iamb_test.ok(not (api_service.play_due(secret, 10) -> 'due') ? 'ines-token.AO-J1x_y',
                         'a purchase that ended 40 days ago is not checked again');
    -- The sweep's poke: none without an address; with one, the secret and nothing else.
    update iamb.play_purchase set checked_at = now_ms - 8 * day where token = 'ines-new-token';
    perform iamb_private.play_sweep();
    perform iamb_test.eq((select count(*) from net.sent where headers ? 'x-iamb-play'), 0::bigint, 'no address, no poke');
    perform iamb_private.play_configure('https://example.supabase.co/functions/v1/play-verify');
    begin
        perform iamb_private.play_configure('http://example.test/');
        perform iamb_test.ok(false, 'a plain http address is refused');
    exception when raise_exception then null;
    end;
    perform iamb_private.play_sweep();
    perform iamb_test.ok((select headers ->> 'x-iamb-play' = secret and url = 'https://example.supabase.co/functions/v1/play-verify'
                                 and body = '{}'::jsonb
                          from net.sent where headers ? 'x-iamb-play' order by n desc limit 1),
                         'the poke carries the secret and nothing else');

    -- A subscription set by hand wins; the Play one waits as cancelled.
    insert into iamb.subscription (id, user_id, plan_id, status, started_at, source)
    values (gen_random_uuid(), tom, 'merino', 'active', now_ms, 'manual');
    r := api_service.play_record(tom, 'tom-token', 'merino', 'SUBSCRIPTION_STATE_ACTIVE', now_ms + 30 * day, false);
    perform iamb_test.ok(r ->> 'error' is null, 'recorded beside a manual one ' || r::text);
    perform iamb_test.eq((select count(*) from iamb.subscription where user_id = tom and status = 'active'), 1::bigint,
                         'still one active subscription');

    -- The switch back: everybody syncs again.
    perform iamb_private.sync_needs_plan(false);
    perform iamb_test.ok(iamb_test.hello('tom') ->> 'error' is null, 'the default plan syncs again');
    -- Deleting the account's data deletes its purchases; the token can then be claimed again.
    r := api_service.delete_account_data(ines);
    perform iamb_test.ok(r ->> 'error' is null, 'deleted ' || r::text);
    perform iamb_test.eq((select count(*) from iamb.play_purchase where user_id = ines), 0::bigint, 'purchases gone with the account');
    perform iamb_test.eq((select count(*) from iamb.subscription where user_id = ines), 0::bigint, 'and its Play subscriptions');
    r := api_service.play_record(tom, 'ines-new-token', 'merino', 'SUBSCRIPTION_STATE_ACTIVE', now_ms + day, false);
    perform iamb_test.ok(r ->> 'error' is null, 'claimed again from another account ' || r::text);
end
$$;
