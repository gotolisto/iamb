-- Iamb server, migration 24: a push wakes a phone when something it can read changes (ADR-0036
-- points 4 and 5).
--
-- A phone's app is closed most of the time, so the live channel (section 6.6) does not reach it.
-- Instead the server asks Firebase Cloud Messaging to deliver an empty data message ("sync") to
-- the phone, which then runs a round. The message carries no row, id, name or text.
--
--  - **The token.** A device that can receive pushes registers its FCM token with
--    `api.set_push_token` (a null or empty token removes it). The token is kept in
--    `iamb.push_target` (row-level security on, no policy, no grant), not on the device row:
--    `iamb.device` is readable by the account's own sessions, and the token is never read back
--    by anybody but the server. A token that
--    another device row holds is moved to the caller (the same phone, reinstalled and signed in
--    again). A revoked device, or one whose session has ended, gets no push, and the sweep below
--    deletes its token; deleting the device row deletes it too.
--  - **The queue.** When a write commits, the feed heads of every user who can read it go up
--    (`feed_flush`). A trigger on `iamb.feed_head` marks every other device of that user with a
--    token as `pending`: not the device that made the write, which already has it. A device is
--    woken at most once every five seconds (`wake_at`); FCM's collapse key keeps one message for
--    a phone that is offline.
--  - **The poke.** When a device becomes pending (it was not already), the trigger asks the edge
--    function `push-wake` to run, once per transaction, through `pg_net` (`net.http_post`, queued
--    in the transaction and sent after it commits). The request carries a secret that this
--    migration makes and that only the database and the function's call to
--    `api_service.push_take` see; the function holds no copy, it hands the header to the database
--    to check. Where `pg_net` is missing or the function's address is not set
--    (`iamb_private.push_configure`), nothing is sent and the phones sync every 15 minutes.
--  - **The sweep.** Every minute (`pg_cron`, where installed) a wake that has waited more than 30
--    seconds is poked again (a poke that was lost), and the tokens of revoked devices and ended
--    sessions are deleted.
--  - **The function's calls.** `api_service.push_take(secret, limit)` answers the devices due now
--    with their tokens, marks them sent, and says when the next one is due;
--    `api_service.push_forget(device, token)` deletes a token Firebase reports as unregistered.
--
-- Lock order (C24): device rows, profiles, feed heads, then `push_target` rows. The trigger runs
-- under the feed-head locks and locks the targets of that user's devices in id order; a device
-- belongs to one user, so two transactions that lock the same targets hold the same feed head and
-- run one after the other. `push_take` locks only targets, and skips those another call holds.

create table if not exists iamb.push_target (
    device_id     uuid    primary key references iamb.device (id) on delete cascade,
    token         text    not null,
    registered_at bigint  not null,
    pending       boolean not null default false,
    wake_at       bigint  not null default 0,
    sent_at       bigint
);
create unique index if not exists push_target_token on iamb.push_target (token);
create index if not exists push_target_due on iamb.push_target (wake_at) where pending;
alter table iamb.push_target enable row level security;

-- One row: the edge function's address (set after deploying it) and the secret of the poke.
create table if not exists iamb.push_config (
    id     integer primary key check (id = 1),
    url    text,
    secret text not null
);
alter table iamb.push_config enable row level security;
-- 244 random bits from two version 4 uuids (gen_random_uuid uses the strong random source).
insert into iamb.push_config (id, secret)
values (1, replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', ''))
on conflict (id) do nothing;

revoke all on iamb.push_target, iamb.push_config from public, anon, authenticated, service_role;

-- How long a device waits between two pushes, in milliseconds.
create or replace function iamb_private.push_gap() returns bigint
language sql immutable set search_path = pg_catalog, pg_temp as $$ select 5000::bigint $$;

-- Asks the edge function to send what is due. Sent by `pg_net` after the transaction commits;
-- nothing when `pg_net` is not installed or the address is not set.
create or replace function iamb_private.push_poke() returns void
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
declare
    c iamb.push_config;
begin
    select * into c from iamb.push_config where id = 1;
    if c.url is null or pg_catalog.to_regprocedure('net.http_post(text,jsonb,jsonb,jsonb,integer)') is null then
        return;
    end if;
    perform net.http_post(
        url := c.url,
        body := '{}'::jsonb,
        params := '{}'::jsonb,
        headers := jsonb_build_object('Content-Type', 'application/json', 'x-iamb-wake', c.secret),
        timeout_milliseconds := 5000);
end
$$;

-- The trigger: a user's feed head went up, so every other device of theirs with a token is due.
create or replace function iamb_private.push_queue() returns trigger
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
declare
    now_ms bigint := iamb_private.now_ms();
    writer uuid := iamb_private.token_session();
    ids    uuid[];
    fresh  integer;
begin
    select array_agg(t.device_id order by t.device_id) into ids
    from iamb.push_target t join iamb.device d on d.id = t.device_id
    where d.user_id = new.user_id and d.revoked_at is null
      and (writer is null or d.session_id <> writer);
    if ids is null then
        return null;
    end if;
    perform 1 from iamb.push_target where device_id = any (ids) order by device_id for update;
    select count(*) into fresh from iamb.push_target where device_id = any (ids) and not pending;
    -- A device already pending keeps its time; one that is not waits out the gap after its last push.
    update iamb.push_target
    set wake_at = case when pending then wake_at
                       else greatest(now_ms, coalesce(sent_at, 0) + iamb_private.push_gap()) end,
        pending = true
    where device_id = any (ids);
    if fresh > 0 and coalesce(current_setting('iamb.push_poked', true), '') <> '1' then
        perform set_config('iamb.push_poked', '1', true);
        perform iamb_private.push_poke();
    end if;
    return null;
end
$$;

drop trigger if exists push_queue on iamb.feed_head;
create trigger push_queue after update of head on iamb.feed_head
for each row when (new.head > old.head) execute function iamb_private.push_queue();

-- Every minute: poke again for a wake that has waited too long, and delete the tokens of revoked
-- devices and ended sessions.
create or replace function iamb_private.push_sweep() returns void
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
declare
    now_ms bigint := iamb_private.now_ms();
begin
    delete from iamb.push_target t
    where not exists (select 1 from iamb.device d join auth.sessions s on s.id = d.session_id
                      where d.id = t.device_id and d.revoked_at is null
                        and (s.not_after is null or s.not_after > now()));
    if exists (select 1 from iamb.push_target where pending and wake_at < now_ms - 30000) then
        perform iamb_private.push_poke();
    end if;
end
$$;

-- Records where the edge function is, after it is deployed (the operator, or apply.sh). A null
-- address stops the pokes.
create or replace function iamb_private.push_configure(p_url text) returns void
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
begin
    if p_url is not null and p_url !~ '^https://[A-Za-z0-9.-]+(:[0-9]+)?/' then
        raise exception 'push_configure: an https address is needed';
    end if;
    update iamb.push_config set url = p_url where id = 1;
end
$$;

-- The core of `api.set_push_token`: the caller's device row is locked by `enter`.
create or replace function iamb_private.acct_set_push_token(dev uuid, p_token text)
returns jsonb
language plpgsql volatile set search_path = pg_catalog, pg_temp as $$
begin
    if p_token is null or p_token = '' then
        delete from iamb.push_target where device_id = dev;
        return jsonb_build_object('error', null);
    end if;
    if octet_length(p_token) > 4096 or p_token !~ '^[A-Za-z0-9_:.-]+$' then
        return iamb_private.err('invalid');
    end if;
    -- The same phone under an older device row (reinstalled, signed in again): the token moves.
    delete from iamb.push_target where token = p_token and device_id <> dev;
    insert into iamb.push_target as t (device_id, token, registered_at)
    values (dev, p_token, iamb_private.now_ms())
    on conflict (device_id) do update set token = excluded.token, registered_at = excluded.registered_at
    where t.token <> excluded.token;
    return jsonb_build_object('error', null);
end
$$;

create or replace function api.set_push_token(device uuid, protocol integer, token text)
returns jsonb language plpgsql volatile security definer set search_path = pg_catalog, pg_temp
set statement_timeout = '8s' as $$
declare e jsonb := iamb_private.enter(device, protocol, 'set_push_token');
begin
    if e ->> 'error' is not null then return e; end if;
    return iamb_private.finish(e, iamb_private.acct_set_push_token(device, token));
end $$;

-- `api_service.push_take`: called by the edge function `push-wake` with the service key and the
-- secret the poke carried. Answers up to `p_limit` devices due now with their tokens (one entry per
-- token) and marks them sent; `next_in` is the time until the next wake, or null.
create or replace function api_service.push_take(p_secret text, p_limit integer)
returns jsonb language plpgsql volatile security definer set search_path = pg_catalog, pg_temp
set statement_timeout = '8s' as $$
declare
    now_ms bigint := iamb_private.now_ms();
    due    jsonb;
    nxt    bigint;
begin
    if p_secret is null or not exists (select 1 from iamb.push_config where id = 1 and secret = p_secret) then
        return jsonb_build_object('error', 'forbidden');
    end if;
    with picked as (
        select t.device_id from iamb.push_target t
        where t.pending and t.wake_at <= now_ms
        order by t.wake_at, t.device_id
        limit greatest(1, least(coalesce(p_limit, 100), 500))
        for update skip locked
    ), sent as (
        update iamb.push_target t set pending = false, sent_at = now_ms
        from picked p where t.device_id = p.device_id
        returning t.device_id, t.token
    )
    select coalesce(jsonb_agg(jsonb_build_object('device', s.device_id, 'token', s.token) order by s.device_id), '[]')
    into due
    from sent s join iamb.device d on d.id = s.device_id join auth.sessions x on x.id = d.session_id
    where d.revoked_at is null and (x.not_after is null or x.not_after > now());
    select min(wake_at) into nxt from iamb.push_target where pending;
    return jsonb_build_object('error', null, 'due', due,
                              'next_in', case when nxt is null then null else greatest(0, nxt - now_ms) end);
end $$;

-- `api_service.push_forget`: Firebase said the token is no longer registered.
create or replace function api_service.push_forget(p_device uuid, p_token text)
returns jsonb language plpgsql volatile security definer set search_path = pg_catalog, pg_temp
set statement_timeout = '8s' as $$
begin
    delete from iamb.push_target where device_id = p_device and token = p_token;
    return jsonb_build_object('error', null);
end $$;

-- The schedule of the sweep, where pg_cron is installed (the daily job is scheduled the same way).
do $$
begin
    if exists (select 1 from pg_extension where extname = 'pg_cron') then
        perform cron.unschedule(jobid) from cron.job where jobname = 'iamb-push-sweep';
        perform cron.schedule('iamb-push-sweep', '* * * * *', 'select iamb_private.push_sweep()');
    end if;
end
$$;

-- pg_net sends the poke; installed where the platform offers it.
do $$
begin
    if exists (select 1 from pg_available_extensions where name = 'pg_net')
       and not exists (select 1 from pg_extension where extname = 'pg_net') then
        create extension pg_net;
    end if;
end
$$;

-- Grants: as in migration 110600. `api` for authenticated; the new helpers for the tables' owner
-- only; `api_service` for service_role only.
revoke execute on function iamb_private.push_gap(), iamb_private.push_poke(), iamb_private.push_queue(),
                           iamb_private.push_sweep(), iamb_private.push_configure(text),
                           iamb_private.acct_set_push_token(uuid, text)
    from public, anon, authenticated, service_role;
revoke execute on function api.set_push_token(uuid, integer, text) from public, anon, service_role;
grant execute on function api.set_push_token(uuid, integer, text) to authenticated;
revoke execute on function api_service.push_take(text, integer), api_service.push_forget(uuid, text)
    from public, anon, authenticated;
grant execute on function api_service.push_take(text, integer), api_service.push_forget(uuid, text) to service_role;
