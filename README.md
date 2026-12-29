# SCMSM

Supply Chain Monitoring for Sensitive Materials.

## Build the frontend locally

Install Node.js 20.19+ (or 22.12+) and npm, then run:

```sh
npm ci --prefix web
npm run build --prefix web
```

The static frontend is written to `web/dist`. Authentication and live telemetry
require the SCMSM Rust API to be running locally.
