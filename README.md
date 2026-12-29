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

## Run the full application locally

After the frontend and backend branches are both merged into `main`, install
Rust, Node.js 20.19+ (or 22.12+), and npm. Copy `.env.example` to `.env`, set
the master account credentials in `.env`, then run:

```sh
cp .env.example .env
npm ci --prefix web
npm run dev
```

The local database is created from `data/schema.sql` by default. A saved
database is optional; it is not required to build or run a fresh installation.

## Separate private database repository (optional)

[`byfnoel/scmsm-db`](https://github.com/byfnoel/scmsm-db) is a separate private
GitHub repository for the project's private database data. It is not part of
this public source repository, and only accounts granted access can clone it.
A database is optional for building: a fresh local database is created from
`data/schema.sql`.

To combine the public project with your private database for local use, keep
both checkouts side by side. The private repository should contain `scmsm.db`
at its root:

```sh
git clone git@github.com:byfnoel/scmsm-db.git ../scmsm-db
SCMSM_DATABASE_URL="sqlite://../scmsm-db/scmsm.db" npm run dev
```

To update the private database checkout later, run `git -C ../scmsm-db pull`.
The private checkout stays outside the public repository, so its contents
cannot be committed accidentally. Never push its database, credentials, or
backups to `byfnoel/scmsm`.
