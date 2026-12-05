# Milo counts receiver

A small service that receives anonymous daily usage counts from Milo and shows them on a private dashboard. It stores only totals. It never stores an installation ID, an IP address, a request record or a timestamp of a request.

Release builds of Milo report to `https://counts.usemilo.net/v1/counts`. Releases v0.1.9 to v0.2.0 were built to report to an earlier receiver hosted by Railway. That receiver is retired, so those releases are no longer counted.

Stack: Bun 1.4.5 (as for the [pairing relay](../README.md)), its built-in HTTP server and Postgres client, and PostgreSQL 14 or later (`counts.usemilo.net` uses 18). There are no npm dependencies.

## Contract

`POST /v1/counts` with `content-type: application/json` and exactly this body, at most 128 bytes:

```json
{"day":"YYYY-MM-DD","new_install":false,"monthly_active":false}
```

- Every accepted request counts one daily active for `day`. `new_install` adds one to that day's new installs. `monthly_active` adds one to the calendar month of `day`.
- `day` is a UTC date, from two days before today to one day after (the extra day allows for a fast client clock). Older, later and impossible dates get `400`. Unknown, missing or mistyped fields get `400`; a wrong content type gets `415`; a larger body gets `413`.
- Success is `204` with no body. `429` (with `Retry-After`) means the global limiter is spent, and `503` means the database is unavailable. A client should drop a day it cannot report rather than retry in a loop.
- There are no redirects, cookies or CORS headers. Reports and dashboard responses are `no-store`; authenticated browsers can cache only the static artwork.

Other routes: `GET /healthz` (process is up), `GET /readyz` (database answers), and `GET /` (the dashboard, with `?days=7`, `30` or `90`). Anything else is `404`.

## Data

`schema.sql` creates two tables and is applied at start. `milo_counts_daily` holds one row per day (daily active, new installs). `milo_counts_monthly` holds one row per month (monthly active), so no per-day "first seen this month" history exists. A report updates both in one transaction with `INSERT … ON CONFLICT DO UPDATE SET n = n + …`, so concurrent reports never lose a count and a failed write changes neither table.

## Limits and privacy

- One fixed global token bucket limits `POST /v1/counts` (200 burst, 50 per second). The service keeps no per-client state and never reads the client address.
- The dashboard checks HTTP Basic credentials, compared in constant time, before reading the database. There is no attempt limiter, so its protection is the length of the two random credentials; do not shorten them. Because it keeps no per-client state, it cannot rate-limit guessing by source.
- The application logs startup or a generic startup failure. Even a failed write produces no per-request log. Use `/readyz` to check the database connection.
- **Hosting logs are separate.** They are kept independently of the application, whatever hosts it. Do not export, join or query them to count installations, and do not promise a retention period the host does not guarantee.
  - `counts.usemilo.net` is reached only through Cloudflare, which ends the TLS connection and processes each request, then passes it to a server at Hetzner in Germany. The proxy on that server writes an access log with the client address as Cloudflare forwarded it, the request host and path, the status and the user agent. It does not log request bodies. The log is rotated by size (about 20 MB a file, five compressed generations kept), not by age, so an entry lasts until newer traffic pushes it out and there is no retention period in days. A traffic summary derived from the log stores anonymized addresses only.
  - On any other host, find out what its ingress records before sending client traffic. A managed platform's HTTP edge typically keeps the source address, path and request time for a window that depends on the plan. Confirm underlying retention, access and copies with the provider for the actual service; do not promise that a dashboard visibility window is a deletion deadline.
- The dashboard is served with `Cache-Control: no-store, private`, a CSP with no scripts, `X-Frame-Options: DENY`, `noindex` and no referrer. HTTP Basic credentials are only as private as the connection, so use it only over TLS. The ingress in front ends that connection, Cloudflare for `counts.usemilo.net`, and so handles the credentials too.

## Configuration

| Variable | Meaning |
| --- | --- |
| `DATABASE_URL` | Postgres connection URL. |
| `MILO_COUNTS_ADMIN_USER` | Dashboard username: 16 to 128 letters, digits, `-` or `_`. Generate it randomly. |
| `MILO_COUNTS_ADMIN_PASSWORD` | Dashboard password: 32 to 256 printable ASCII characters. Generate it randomly. |
| `PORT` | Listen port. The host supplies it; the default is `6130`. |
| `MILO_COUNTS_HOST` | Listen address. Default `127.0.0.1`; the image sets `0.0.0.0`. |

The service refuses to start unless both credentials are set and well formed. There is no default. Never put these values in the repository, the image, a bundle or a log. Credential creation and rotation: see [Deploy](#deploy).

## Deploy

Counts is two containers on a container host, behind a proxy that terminates TLS: this receiver and a PostgreSQL that belongs to it alone. Nothing in the repository creates them, and a pull request is not authorization to provision or change them. Complete the [staging log preflight](#before-any-client-traffic-staging-log-preflight) before allowing client traffic.

- **Receiver.** Build `hosted/counts/Dockerfile` with `hosted/counts` as the build context: `docker build -t milo-counts hosted/counts`. The image runs as the unprivileged `bun` user, needs no volume and listens on `0.0.0.0`, on `PORT` or `6130`. Point the proxy at that port. Gate a deployment on `/readyz`, which is ready only when the database answers; the image's own `HEALTHCHECK` asks it. Run one instance: the global limiter lives in the process, so two instances double it.
- **Database.** A dedicated PostgreSQL with its own persistent storage and a generated password. It is private: no published port, no public TCP proxy and no public domain. The receiver reaches it over a private network that only the two containers share, and is the only service that holds its connection URL. Do not put the tables in a database that something else uses.
- **Variables.** Set the three in [Configuration](#configuration) on the receiver only, in the host's secret store. `DATABASE_URL` names the database by its private address. Generate the two admin values independently and at random, for example 32 and 64 lowercase hexadecimal characters from a password manager, and store them where an authorized owner can read them back: a value that can never be read again is a lost dashboard, not a safer one. Add no other variables.
- **Public address.** One HTTPS hostname serves submissions and the authenticated dashboard. Add it only after the preflight passes: whatever ends the TLS connection sees client addresses the receiver never reads, so its logs decide whether client traffic may be sent. No admin credential belongs in the Milo binary or the public website. Keep the receiver apart from the website, the settings editor and the pairing relay.
- **Login.** Before enabling clients, [separate the runtime login from the database owner](receiver-role.md). A restricted login verifies the existing schema at start; only a migration owner creates it.

### Credentials and rotation

Use the admin values in the browser's HTTP authentication prompt over HTTPS. Never put them in URLs, shell arguments, logs or screenshots. A fresh browser without them must see nothing. Redeploying reuses the saved variables.

Rotate explicitly. Replace both values with independently generated ones, change them together, deploy, wait for the old container to stop, and check in private browser sessions that the old pair fails and the new pair works. Clearing either variable makes the receiver refuse to start. An authorized owner recovers a forgotten password from the secret store; do not provision a second receiver and database to get new credentials.

## Abuse limitation

The receiver cannot tell one client from another, so it cannot stop a determined sender. Anyone who can reach it can add to today's totals: the global limiter only caps the rate (50 reports per second sustained) and a flood fills the limiter for real clients too. A valid payload carries no secret, so the counts are an approximate, unauthenticated signal, not evidence. Only four distinct days (and at most two months) are accepted at any time, so a flood cannot grow storage. If abuse matters, handle it at a layer that is itself reviewed for what it logs, and never by adding identifiers here.

## Before any client traffic: staging log preflight

Run these in a staging environment with synthetic data first and record the result in the pull request.

1. Map the HTTPS path. Send only synthetic success, rejection and outage requests in staging. Inspect the application's output, metric labels and traces: no client addresses, forwarded headers, credentials, request bodies or individual events. Inspect provider HTTP logs separately and document their fields and access. Confirm proxies don't retry POST on timeout or upstream failure.
2. Review Postgres statement, duration, error and bind-parameter logging, auditing, query tracing and replication/backup exports. Postgres needs WAL to recover transactions; aggregate tables do **not** guarantee that infrastructure has no transaction-level history. Record who can access each copy (including WAL archives and snapshots), its retention and deletion policy. Verify the provider's actual retention in writing, not just the time range visible in its console.
3. Confirm the Postgres service has no public TCP proxy or public domain, and that the receiver is the only service holding its connection URL.
4. Confirm an unauthenticated request to the dashboard gets `401` and shows nothing, and that the admin variables are set on this service only.
5. Stop if the application or its database records individual requests, if a service logs credentials or bodies, or if the observed hosting behavior differs from the disclosure. Obtain approval before provisioning, assigning a domain, enabling a reporting endpoint in a build, or releasing it.

## Test

The tests need a Postgres. `scripts/pg-ephemeral.sh COMMAND [ARGS...]` starts a throwaway, unprivileged cluster in a private temporary directory, runs the command, then stops the cluster and deletes the directory, whatever the command's outcome. The cluster listens on `127.0.0.1` and in that directory only, and needs a random password that exists only in the command's environment as `DATABASE_URL` and `MILO_COUNTS_TEST_DATABASE_URL`. Nothing is printed. `PG_BIN` is the directory holding `initdb`, `pg_ctl`, `postgres` and `createdb`; leave it unset when they are on `PATH`.

```sh
cd hosted/counts
PG_BIN=/usr/lib/postgresql/18/bin scripts/pg-ephemeral.sh bun test ./counts.integration.ts
```

For the full native path, run `hosted/counts/scripts/pg-ephemeral.sh python3 tests/anonymous-counts.py` from the repository root. It compiles a disposable Milo with a loopback-only endpoint, opens real terminal panes, verifies silence until a later eligible launch, and reads the resulting total from the authenticated dashboard after restarting the receiver.

The suite creates and drops its own database. It is named `counts.integration.ts` so the relay's `bun test` in `hosted/` does not pick it up; run it by that path. It uses synthetic dates and credentials only, calls the handler directly, and opens one loopback socket to check that nothing redirects and that oversize bodies are refused.

Without root, fetch `postgresql-18`, `libpq5` and `liburing2` with `apt download`, unpack each with `dpkg -x` into one directory, and run with `LD_LIBRARY_PATH` set to its `usr/lib/x86_64-linux-gnu`.

### Run it by hand

```sh
export DATABASE_URL=… MILO_COUNTS_ADMIN_USER=… MILO_COUNTS_ADMIN_PASSWORD=… PORT=6130
bun run --no-env-file server.ts
curl -i -X POST http://127.0.0.1:6130/v1/counts -H 'content-type: application/json' \
  -d "{\"day\":\"$(date -u +%F)\",\"new_install\":true,\"monthly_active\":false}"
```

Open `http://127.0.0.1:6130/` in a browser and sign in with the two variables. For a native client end to end test, point a development build at that origin with a throwaway database, then read the totals with `psql`. Use synthetic data only, never a live service.
