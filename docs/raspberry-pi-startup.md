# Run SCMSM locally

Install Rust and Node.js 20.19+ (or 22.12+). From the repository root, install
the frontend dependencies once, then start the whole app with one command:

```sh
npm install --prefix web
npm run dev
```

Open <http://localhost:5173>. `npm run dev` starts the Rust API, telemetry
device process, and Vite dashboard. The API stores users and telemetry in
`data/scmsm.db`. Press Ctrl-C to stop all processes.

The local `.env` file supplies the initial admin account. If it is missing,
copy `.env.example` to `.env` and set `SCMSM_MASTER_EMAIL` and
`SCMSM_MASTER_PASSWORD` before starting. The account is created in SQLite on
the first start only. The local `.env` and database are ignored by Git.

The demo login in this checkout is `admin@scmsm` and the password you chose
for the local `.env`. Do not expose this development server to the internet.

## Raspberry Pi sensors

Wire the sensors as shown in
[`raspberry-pi-setup.md`](raspberry-pi-setup.md). Run the same command on the
Pi to start the API, dashboard, and device process. In the dashboard, switch
the device to **Real hardware** after confirming Test mode works. The device
process reads GPIO17 for the D-SUN PIR and GPIO4 for the 3-pin DHT11, then
sends sensor telemetry directly to the local API over HTTP.
