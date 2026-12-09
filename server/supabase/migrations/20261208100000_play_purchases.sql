-- Iamb server, migration 25: sync comes with Merino, a Google Play subscription.
--
-- The Android app sells Merino through Google Play Billing (apps/android, `sync/PlayBilling.kt`).
-- What a phone says it bought is not believed: the edge function `play-verify` asks Google Play's
-- Developer API about the purchase token, and only then records it here with the service key.
--
--  - **The plan.** `merino` is a user plan with the default plan's limits and sync. A Google Play
--    purchase gives it through a row of `iamb.subscription` (`source = 'google_play'`), which ends
--    at the purchase's expiry time (`ends_at`): `user_plan` now ignores a subscription that has
--    ended, so a cancelled Merino stops at the end of what was paid for without anybody checking.
--  - **The gate.** `hello` already answers `plan` to an account whose plan has no sync (§5.10);
--    every round starts with `hello`, so a device stops syncing at its next round after Merino
--    ends. Nothing changes for anybody until the operator runs
--    `select iamb_private.sync_needs_plan(true)`, which takes sync out of the default plan (and
--    `false` puts it back). Until then everybody syncs, as before.
--  - **The purchases.** `iamb.play_purchase` holds each purchase token Google Play confirmed, the
--    account that claimed it first (a token belongs to one account: another account's claim is
--    refused with `taken`), Google's state and expiry time, and when it was last checked.
--    Row-level security on, no policy, no grant: only the server reads it. Deleting the account's
--    data deletes them. The subscription row
--    keeps the token's SHA-256, never the token.
--  - **The checks.** A phone sends its token after a purchase, after signing in and once a day;
--    the edge function checks it with Google and calls `api_service.play_record`. Every hour
--    (`pg_cron`, where installed) `iamb_private.play_sweep` asks the edge function to check again
--    the purchases that end within three days, have ended in the last 35 days (Google's account
--    hold), or were last checked a week ago: renewals, cancellations and holds reach the server
--    even when the phone is not used. The sweep's request carries a secret this migration makes
--    (`iamb.play_config`); the function hands it to `api_service.play_due`, which refuses a wrong
--    one. Where `pg_net` is missing or the function's address is not set
--    (`iamb_private.play_configure`), there is no sweep and the phones' checks keep the rows
--    current.
--
-- Locks: `play_record` locks the account's purchase rows in token order, then its subscription
-- rows; no other function locks either.

-- ---------------------------------------------------------------------------------------------
-- The plan
-- ---------------------------------------------------------------------------------------------

insert into iamb.plan (id, scope, name, limits, features, is_default, active)
select 'merino', 'user', 'Merino', p.limits, '{"sync": true}'::jsonb, false, true
from iamb.plan p where p.id = 'default-user'
on conflict (id) do nothing;

-- A subscription counts until it ends (`ends_at`, when set).
create or replace function iamb_private.user_plan(u uuid) returns iamb.plan
language sql stable set search_path = pg_catalog, pg_temp as $$
    select coalesce(
        (select p from iamb.subscription s join iamb.plan p on p.id = s.plan_id
         where s.user_id = u and s.status = 'active' and p.active
           and (s.ends_at is null or s.ends_at > iamb_private.now_ms())
         order by s.ends_at desc nulls first limit 1),
        (select p from iamb.plan p where p.scope = 'user' and p.is_default limit 1))
$$;

create or replace function iamb_private.group_plan(g uuid) returns iamb.plan
language sql stable set search_path = pg_catalog, pg_temp as $$
    select coalesce(
        (select p from iamb.subscription s join iamb.plan p on p.id = s.plan_id
         where s.profile_id = g and s.status = 'active' and p.active
           and (s.ends_at is null or s.ends_at > iamb_private.now_ms())
         order by s.ends_at desc nulls first limit 1),
        (select p from iamb.plan p where p.scope = 'group' and p.is_default limit 1))
$$;

-- The operator's switch: `true` takes sync out of the default plan, so that only Merino (or
-- another plan with sync) syncs; `false` gives everybody sync again.
create or replace function iamb_private.sync_needs_plan(p_on boolean) returns void
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
begin
    if p_on is null then
        raise exception 'sync_needs_plan: true or false';
    end if;
    update iamb.plan set features = features || jsonb_build_object('sync', not p_on)
    where id = 'default-user';
end
$$;

-- ---------------------------------------------------------------------------------------------
-- The purchases
-- ---------------------------------------------------------------------------------------------

create table if not exists iamb.play_purchase (
    token      text    primary key,
    user_id    uuid    not null,
    product    text    not null,
    state      text    not null,
    expires_at bigint,
    test       boolean not null default false,
    created_at bigint  not null,
    checked_at bigint  not null
);
create index if not exists play_purchase_user on iamb.play_purchase (user_id);
create index if not exists play_purchase_checked on iamb.play_purchase (checked_at);
alter table iamb.play_purchase enable row level security;

-- One row: the edge function's address (set after deploying it) and the secret of the sweep.
create table if not exists iamb.play_config (
    id     integer primary key check (id = 1),
    url    text,
    secret text not null
);
alter table iamb.play_config enable row level security;
insert into iamb.play_config (id, secret)
values (1, replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', ''))
on conflict (id) do nothing;

revoke all on iamb.play_purchase, iamb.play_config from public, anon, authenticated, service_role;

-- Deleting an account's data (`api_service.delete_account_data`, which deletes its `user_profile`)
-- deletes its purchases too; the same Google account can then claim them from a new account.
create or replace function iamb_private.play_forget_account() returns trigger
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
begin
    delete from iamb.play_purchase where user_id = old.user_id;
    delete from iamb.subscription where user_id = old.user_id and source = 'google_play';
    return null;
end
$$;

drop trigger if exists play_forget_account on iamb.user_profile;
create trigger play_forget_account after delete on iamb.user_profile
for each row execute function iamb_private.play_forget_account();

-- Whether Google Play's state and expiry give Merino now. A cancelled subscription
-- (`SUBSCRIPTION_STATE_CANCELED`: it does not renew) still runs to its expiry time.
create or replace function iamb_private.play_entitled(p_state text, p_expires bigint) returns boolean
language sql stable set search_path = pg_catalog, pg_temp as $$
    select p_state in ('SUBSCRIPTION_STATE_ACTIVE', 'SUBSCRIPTION_STATE_IN_GRACE_PERIOD', 'SUBSCRIPTION_STATE_CANCELED')
           and coalesce(p_expires, 0) > iamb_private.now_ms()
$$;

-- `api_service.play_record`: the edge function asked Google Play about `p_token` and records the
-- answer. With `p_user` (a phone's claim) the token is given to that account, unless another
-- account claimed it first (`taken`); without (the sweep) it stays with its account (`unknown` for
-- a token never claimed). Answers the plan the purchase gives now (`merino` or null) and its end.
create or replace function api_service.play_record(p_user uuid, p_token text, p_product text, p_state text,
                                                   p_expires bigint, p_test boolean)
returns jsonb language plpgsql volatile security definer set search_path = pg_catalog, pg_temp
set statement_timeout = '8s' as $$
declare
    now_ms   bigint := iamb_private.now_ms();
    held     iamb.play_purchase;
    u        uuid;
    entitled boolean;
    ref      text;
    sub_id   uuid;
begin
    if p_token is null or octet_length(p_token) > 4096 or p_token !~ '^[A-Za-z0-9._:-]+$'
       or p_product is distinct from 'merino'
       or p_state is null or p_state !~ '^SUBSCRIPTION_STATE_[A-Z_]{1,40}$'
       or (p_expires is not null and p_expires < 0) then
        return jsonb_build_object('error', 'invalid');
    end if;

    select * into held from iamb.play_purchase where token = p_token;
    if held.token is not null and p_user is not null and held.user_id <> p_user then
        return jsonb_build_object('error', 'taken');
    end if;
    u := coalesce(held.user_id, p_user);
    if u is null then
        return jsonb_build_object('error', 'unknown');
    end if;
    if not exists (select 1 from auth.users where id = u) then
        return jsonb_build_object('error', 'invalid');
    end if;

    -- The account's purchases in token order, then its subscription rows.
    insert into iamb.play_purchase (token, user_id, product, state, expires_at, test, created_at, checked_at)
    values (p_token, u, p_product, p_state, p_expires, coalesce(p_test, false), now_ms, now_ms)
    on conflict (token) do nothing;
    perform 1 from iamb.play_purchase where user_id = u order by token for update;
    select * into held from iamb.play_purchase where token = p_token;
    if held.user_id <> u then
        return jsonb_build_object('error', 'taken');
    end if;
    perform 1 from iamb.subscription where user_id = u order by id for update;

    update iamb.play_purchase
    set state = p_state, expires_at = p_expires, test = coalesce(p_test, false), checked_at = now_ms
    where token = p_token;

    entitled := iamb_private.play_entitled(p_state, p_expires);
    ref := encode(sha256(convert_to(p_token, 'UTF8')), 'hex');
    select id into sub_id from iamb.subscription where source = 'google_play' and external_ref = ref;

    if entitled then
        -- A newer purchase of the same person (a resubscription) replaces the older one.
        update iamb.subscription set status = 'cancelled'
        where user_id = u and source = 'google_play' and status = 'active' and external_ref <> ref;
    end if;
    -- At most one active subscription per account: another kind (set by hand) wins, and this one
    -- is kept as cancelled, to come back when that one ends.
    if entitled and exists (select 1 from iamb.subscription
                            where user_id = u and status = 'active' and source <> 'google_play') then
        entitled := false;
    end if;

    if sub_id is null then
        insert into iamb.subscription (id, user_id, plan_id, status, started_at, ends_at, source, external_ref)
        values (iamb_private.uuid7(), u, 'merino', case when entitled then 'active' else 'cancelled' end,
                now_ms, p_expires, 'google_play', ref);
    else
        update iamb.subscription
        set status = case when entitled then 'active' else 'cancelled' end, ends_at = p_expires
        where id = sub_id;
    end if;

    return jsonb_build_object('error', null,
                              'plan', case when iamb_private.play_entitled(p_state, p_expires) then 'merino' end,
                              'ends_at', p_expires);
end $$;

-- `api_service.play_due`: the sweep's call, with the secret its request carried. Answers up to
-- `p_limit` tokens to check again and marks them checked (the edge function records each answer).
create or replace function api_service.play_due(p_secret text, p_limit integer)
returns jsonb language plpgsql volatile security definer set search_path = pg_catalog, pg_temp
set statement_timeout = '8s' as $$
declare
    now_ms bigint := iamb_private.now_ms();
    hour   bigint := 3600000;
    day    bigint := 24 * 3600000;
    due    jsonb;
begin
    if p_secret is null or not exists (select 1 from iamb.play_config where id = 1 and secret = p_secret) then
        return jsonb_build_object('error', 'forbidden');
    end if;
    with picked as (
        select p.token from iamb.play_purchase p
        where p.checked_at < now_ms - 6 * hour
          and coalesce(p.expires_at, 0) > now_ms - 35 * day
          and (coalesce(p.expires_at, 0) < now_ms + 3 * day or p.checked_at < now_ms - 7 * day)
        order by p.checked_at, p.token
        limit greatest(1, least(coalesce(p_limit, 50), 200))
        for update skip locked
    ), marked as (
        update iamb.play_purchase p set checked_at = now_ms
        from picked x where p.token = x.token
        returning p.token
    )
    select coalesce(jsonb_agg(m.token order by m.token), '[]') into due from marked m;
    return jsonb_build_object('error', null, 'due', due);
end $$;

-- Asks the edge function to check the purchases that are due. Sent by `pg_net` after the
-- transaction commits; nothing when `pg_net` is not installed, the address is not set, or nothing
-- is due.
create or replace function iamb_private.play_sweep() returns void
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
declare
    c      iamb.play_config;
    now_ms bigint := iamb_private.now_ms();
    day    bigint := 24 * 3600000;
begin
    select * into c from iamb.play_config where id = 1;
    if c.url is null or pg_catalog.to_regprocedure('net.http_post(text,jsonb,jsonb,jsonb,integer)') is null then
        return;
    end if;
    if not exists (select 1 from iamb.play_purchase p
                   where p.checked_at < now_ms - 6 * 3600000
                     and coalesce(p.expires_at, 0) > now_ms - 35 * day
                     and (coalesce(p.expires_at, 0) < now_ms + 3 * day or p.checked_at < now_ms - 7 * day)) then
        return;
    end if;
    perform net.http_post(
        url := c.url,
        body := '{}'::jsonb,
        params := '{}'::jsonb,
        headers := jsonb_build_object('Content-Type', 'application/json', 'x-iamb-play', c.secret),
        timeout_milliseconds := 5000);
end
$$;

-- Records where the edge function is, after it is deployed. A null address stops the sweep.
create or replace function iamb_private.play_configure(p_url text) returns void
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
begin
    if p_url is not null and p_url !~ '^https://[A-Za-z0-9.-]+(:[0-9]+)?/' then
        raise exception 'play_configure: an https address is needed';
    end if;
    update iamb.play_config set url = p_url where id = 1;
end
$$;

do $$
begin
    if exists (select 1 from pg_extension where extname = 'pg_cron') then
        perform cron.unschedule(jobid) from cron.job where jobname = 'iamb-play-sweep';
        perform cron.schedule('iamb-play-sweep', '17 * * * *', 'select iamb_private.play_sweep()');
    end if;
end
$$;

-- Grants: as in migration 110600. The helpers for the tables' owner only; `api_service` for
-- service_role only.
revoke execute on function iamb_private.user_plan(uuid), iamb_private.group_plan(uuid),
                           iamb_private.sync_needs_plan(boolean), iamb_private.play_entitled(text, bigint),
                           iamb_private.play_sweep(), iamb_private.play_configure(text),
                           iamb_private.play_forget_account()
    from public, anon, authenticated, service_role;
revoke execute on function api_service.play_record(uuid, text, text, text, bigint, boolean),
                           api_service.play_due(text, integer)
    from public, anon, authenticated;
grant execute on function api_service.play_record(uuid, text, text, text, bigint, boolean),
                          api_service.play_due(text, integer) to service_role;
