-- ADR-0036 points 4 and 5, migration 24: a write wakes the other devices of every user who can
-- read it, once, with no content; the writer's own device is not woken; a device is woken at most
-- once every five seconds; the poke is sent once per transaction; tokens move, are forgotten and
-- are never readable by a device; the edge function's calls need the secret.

-- `net.sent` is the stand-in's record of what pg_net would send (tests/stub/supabase.sql).

do $$
declare
    ids    jsonb := iamb_test.family('edit');
    f1 uuid; f2 uuid; s1 uuid; s2 uuid;
    r      jsonb;
    secret text := (select secret from iamb.push_config where id = 1);
    pokes  bigint;
    due    jsonb;
begin
    f1 := (ids ->> 'f1')::uuid; f2 := (ids ->> 'f2')::uuid; s1 := (ids ->> 's1')::uuid; s2 := (ids ->> 's2')::uuid;
    -- Each of Ines and Tom has a phone besides the computer the family was made on.
    perform iamb_test.new_device('ines_phone', 'ines');
    perform iamb_test.new_device('tom_phone', 'tom');
    perform iamb_test.hello('ines_phone');
    perform iamb_test.hello('tom_phone');

    -- Tokens: a phone registers its own; nonsense is refused; a device cannot read any.
    r := iamb_test.call('ines_phone', 'api.set_push_token(iamb_test.dev(''ines_phone''), 1, ''ines-phone:APA91b_x.y-z'')');
    perform iamb_test.ok(r ->> 'error' is null, 'set_push_token ' || r::text);
    r := iamb_test.call('tom_phone', 'api.set_push_token(iamb_test.dev(''tom_phone''), 1, ''tom-phone:APA91b'')');
    perform iamb_test.ok(r ->> 'error' is null, 'set_push_token tom ' || r::text);
    r := iamb_test.call('tom_phone', 'api.set_push_token(iamb_test.dev(''tom_phone''), 1, ''not a token'')');
    perform iamb_test.eq(r ->> 'error', 'invalid', 'a token with a space');
    r := iamb_test.call('tom_phone', 'api.set_push_token(iamb_test.dev(''ines_phone''), 1, ''tom-phone:other'')');
    perform iamb_test.ok(r ->> 'error' in ('device_conflict', 'device_unknown'), 'another device''s row: ' || r::text);
    perform iamb_test.eq((select token from iamb.push_target where device_id = iamb_test.dev('tom_phone')), 'tom-phone:APA91b',
                         'the refused calls changed nothing');
    perform iamb_test.ok(not has_table_privilege('authenticated', 'iamb.push_target', 'SELECT')
                         and not has_table_privilege('authenticated', 'iamb.push_config', 'SELECT')
                         and not has_table_privilege('service_role', 'iamb.push_target', 'SELECT')
                         and not has_table_privilege('service_role', 'iamb.push_config', 'SELECT'),
                         'no device and not the service key reads tokens or the secret');

    -- No address yet: a write queues the wake but sends no poke.
    r := iamb_test.push('ines', jsonb_build_array(iamb_test.op_snippet(s1, f1, ';hrs', 'Open 9 to 6.', iamb_test.rev('snippet', s1))));
    perform iamb_test.ok(r ->> 'error' is null, 'push ' || r::text);
    perform iamb_test.eq((select count(*) from net.sent), 0::bigint, 'no address, no poke');
    perform iamb_test.ok((select bool_and(pending) from iamb.push_target), 'both phones can read s1, both are due');

    perform iamb_private.push_configure('https://example.supabase.co/functions/v1/push-wake');
    begin
        perform iamb_private.push_configure('http://example.test/');
        perform iamb_test.ok(false, 'a plain http address is refused');
    exception when raise_exception then null;
    end;

    -- The edge function's call: the secret first.
    perform iamb_test.eq(api_service.push_take('wrong', 10) ->> 'error', 'forbidden', 'a wrong secret');
    perform iamb_test.eq(api_service.push_take(null, 10) ->> 'error', 'forbidden', 'no secret');
    r := api_service.push_take(secret, 10);
    due := r -> 'due';
    perform iamb_test.ok(r ->> 'error' is null and jsonb_array_length(due) = 2
                         and due @> jsonb_build_array(jsonb_build_object('device', iamb_test.dev('tom_phone'), 'token', 'tom-phone:APA91b'))
                         and due @> jsonb_build_array(jsonb_build_object('device', iamb_test.dev('ines_phone'), 'token', 'ines-phone:APA91b_x.y-z')),
                         'both phones, each with its token: ' || r::text);
    perform iamb_test.ok(r -> 'next_in' = 'null'::jsonb, 'nothing else is due');
    perform iamb_test.eq(jsonb_array_length(api_service.push_take(secret, 10) -> 'due'), 0, 'taken once');

    -- A private snippet of Ines: her phone is due, Tom's is not (he cannot read it). The first
    -- wake after a push waits out the gap; the poke goes out, with the secret, once.
    perform set_config('iamb.push_poked', '', true);
    r := iamb_test.push('ines', jsonb_build_array(iamb_test.op_snippet(s2, f2, ';priv', 'Still private.', iamb_test.rev('snippet', s2))));
    perform iamb_test.ok(r ->> 'error' is null, 'push private ' || r::text);
    perform iamb_test.ok((select pending from iamb.push_target where device_id = iamb_test.dev('ines_phone')), 'her phone is due');
    perform iamb_test.ok(not (select pending from iamb.push_target where device_id = iamb_test.dev('tom_phone')),
                         'Tom''s phone is not woken by what he cannot read');
    perform iamb_test.ok((select wake_at - sent_at from iamb.push_target where device_id = iamb_test.dev('ines_phone')) >= 5000,
                         'five seconds after the last push');
    select count(*) into pokes from net.sent;
    perform iamb_test.eq(pokes, 1::bigint, 'one poke');
    perform iamb_test.ok((select headers ->> 'x-iamb-wake' = secret and url = 'https://example.supabase.co/functions/v1/push-wake'
                                 and body = '{}'::jsonb
                          from net.sent order by n desc limit 1), 'the poke carries the secret and nothing else');
    r := api_service.push_take(secret, 10);
    perform iamb_test.ok(jsonb_array_length(r -> 'due') = 0 and (r ->> 'next_in')::bigint between 1 and 5000,
                         'not due yet, and when: ' || r::text);

    -- Another write in the same transaction (one request after another): no second poke while the
    -- wake is pending, and its time stays.
    perform set_config('iamb.push_poked', '', true);
    r := iamb_test.push('ines', jsonb_build_array(iamb_test.op_snippet(s2, f2, ';priv', 'Private again.', iamb_test.rev('snippet', s2))));
    perform iamb_test.eq((select count(*) from net.sent), pokes, 'already pending: no poke');

    -- The writer's own phone is not woken by its own write; Tom's is.
    update iamb.push_target set pending = false, sent_at = 0 where true;
    perform set_config('iamb.push_poked', '', true);
    r := iamb_test.push('ines_phone', jsonb_build_array(iamb_test.op_snippet(s1, f1, ';hrs', 'From the phone.', iamb_test.rev('snippet', s1))));
    perform iamb_test.ok(r ->> 'error' is null, 'push from the phone ' || r::text);
    perform iamb_test.ok(not (select pending from iamb.push_target where device_id = iamb_test.dev('ines_phone')), 'not the writer');
    perform iamb_test.ok((select pending from iamb.push_target where device_id = iamb_test.dev('tom_phone')), 'Tom''s phone');
    perform iamb_test.eq((select count(*) from net.sent), pokes + 1, 'one more poke');

    -- The same phone, signed in again under a new device row: the token moves.
    perform iamb_test.new_device('tom_phone2', 'tom');
    perform iamb_test.hello('tom_phone2');
    r := iamb_test.call('tom_phone2', 'api.set_push_token(iamb_test.dev(''tom_phone2''), 1, ''tom-phone:APA91b'')');
    perform iamb_test.ok(r ->> 'error' is null and not exists (select 1 from iamb.push_target where device_id = iamb_test.dev('tom_phone'))
                         and exists (select 1 from iamb.push_target where device_id = iamb_test.dev('tom_phone2')),
                         'the token moved: ' || r::text);

    -- Firebase says unregistered: forgotten, but only with the token it was sent to.
    perform api_service.push_forget(iamb_test.dev('tom_phone2'), 'tom-phone:other');
    perform iamb_test.ok(exists (select 1 from iamb.push_target where device_id = iamb_test.dev('tom_phone2')), 'another token: kept');
    perform api_service.push_forget(iamb_test.dev('tom_phone2'), 'tom-phone:APA91b');
    perform iamb_test.ok(not exists (select 1 from iamb.push_target where device_id = iamb_test.dev('tom_phone2')), 'forgotten');

    -- Signing out removes the token (an empty one).
    r := iamb_test.call('ines_phone', 'api.set_push_token(iamb_test.dev(''ines_phone''), 1, null)');
    perform iamb_test.ok(r ->> 'error' is null and not exists (select 1 from iamb.push_target where device_id = iamb_test.dev('ines_phone')),
                         'signed out: ' || r::text);

    -- A revoked device is not answered, and the sweep deletes its token; so is one whose session ended.
    r := iamb_test.call('ines_phone', 'api.set_push_token(iamb_test.dev(''ines_phone''), 1, ''ines-phone:again'')');
    r := iamb_test.call('tom_phone2', 'api.set_push_token(iamb_test.dev(''tom_phone2''), 1, ''tom-phone:again'')');
    update iamb.push_target set pending = true, wake_at = 0 where true;
    r := iamb_test.call('ines', 'api.revoke_device(iamb_test.dev(''ines''), 1, iamb_test.dev(''ines_phone''))');
    perform iamb_test.ok(r ->> 'error' is null, 'revoke ' || r::text);
    delete from auth.sessions where id = (select session_id from iamb_test.actor where name = 'tom_phone2');
    r := api_service.push_take(secret, 10);
    perform iamb_test.eq(jsonb_array_length(r -> 'due'), 0, 'neither the revoked nor the ended: ' || r::text);
    perform iamb_private.push_sweep();
    perform iamb_test.eq((select count(*) from iamb.push_target), 0::bigint, 'the sweep deleted both tokens');

    -- The sweep pokes again for a wake that has waited too long.
    r := iamb_test.call('tom_phone', 'api.set_push_token(iamb_test.dev(''tom_phone''), 1, ''tom-phone:third'')');
    update iamb.push_target set pending = true, wake_at = iamb_private.now_ms() - 60000 where true;
    select count(*) into pokes from net.sent;
    perform iamb_private.push_sweep();
    perform iamb_test.eq((select count(*) from net.sent), pokes + 1, 'a late wake is poked again');

    perform iamb_test.check_all();
end $$;
