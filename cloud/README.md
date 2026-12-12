# Vice Link list service on Cloudflare

One Worker with a D1 database. It does two jobs:

- **The server list.** It has the same API as `master/` (`POST /v1/heartbeat`,
  `DELETE /v1/heartbeat/{id}`, `GET /v1/servers`, `GET /healthz`), so old mods and servers work with it.
- **Fluxer sign-in.**
  - The mod opens the browser and waits for the result.
  - The token stays on the player's PC.
  - When joining a server, the mod sends a one-use ticket (`/auth`). The server checks it with
    `POST /v1/auth/verify` and marks the player as verified in `/players`.
  - Each player gets a small profile, up to 4 KB, at `GET|PUT /v1/profile`.

Free-plan limits are well above what we need: 100k requests a day, and D1 at 5M reads a day.

## Deploy (you do these; no secret ever goes to anyone else)

You need Node 18+ and a free Cloudflare account.

1. In this folder, log in once (this opens Cloudflare in your browser):
   `npx wrangler login`
2. Create the database. Copy the `database_id` it prints into `wrangler.toml`:
   `npx wrangler d1 create vicelink`
3. Create the tables:
   `npx wrangler d1 execute vicelink --remote --file=schema.sql`
4. Deploy. Wrangler prints the address, e.g. `https://vicelink.<you>.workers.dev`:
   `npx wrangler deploy`
5. Set Fluxer sign-in up. You can skip this step: the server list works without it.
   1. In Fluxer, go to User Settings → Developer → Applications, and create an app.
   2. Set the redirect URL to `https://vicelink.<you>.workers.dev/v1/auth/callback`.
   3. In `wrangler.toml`, set:
      - `PUBLIC_BASE_URL = "https://vicelink.<you>.workers.dev"`
      - `FLUXER_CLIENT_ID = "<the app's client id>"`
   4. Check `FLUXER_AUTHORIZE_URL` against your app page.
   5. Store the two secrets. Wrangler asks for each value, and they never go in a file:
      - `npx wrangler secret put FLUXER_CLIENT_SECRET`
      - `npx wrangler secret put TOKEN_KEY` (type any long random text, 32 characters or more)
   6. Deploy again: `npx wrangler deploy`
6. Point players and servers at it:
   - **Mod:** in `mp.ini`, set `master_url = https://vicelink.<you>.workers.dev`
   - **Dedicated server:** use `--master-url https://vicelink.<you>.workers.dev`. Fluxer
     checks are then on by themselves. `accounts_url =` in `server.ini` overrides that.

`https://<address>/healthz` shows `"accounts": true` once sign-in is set up.

## Test locally

- `npm test` runs the unit tests on Node's built-in SQLite instead of D1.
- `node test/serve.js 8787` serves the Worker locally. In a second shell, run the Rust
  cross-tests against it:
  - `G2MP_WORKER_URL=http://127.0.0.1:8787 cargo test -p gottwoapples-mp --lib worker_ -- --ignored`
  - then the same command with `-p gottwoapples-mp-server`

## Not done (on purpose)

- **Per-IP rate limits for list reads.** The Rust master had them. Add a Cloudflare
  rate-limiting rule on `/v1/*` (Dashboard → Security → WAF) if someone floods it.
- **A Linux build of the dedicated server cannot reach an https list.** WinHTTP is Windows-only.
  A plain `http://` list service still works there.
