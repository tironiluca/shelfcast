# Shelfcast

Shelf prices from the ERP to printed tags and shop screens.

When a price changes in the ERP, the screens in the shop change with it, and the paper tags that no
longer match wait in a list to be printed. A tag on paper and a tag on a screen are the same drawing
of the same data, so they cannot disagree.

![A shop screen with four televisions, two of them on sale](docs/images/screen.png)

- **One program to install.** The service, the database (SQLite) and the UI are a single file for
  Windows, Linux or macOS. A screen is any device with a browser.
- **One connector for any ERP.** It reads a JSON API, a SQL Server database or an exported file, or
  the ERP sends its prices. No ERP is written in the code: a configuration file says where things
  are, and `shelfcast check` shows what arrives to help write it. See
  [docs/connector.md](docs/connector.md).
- **Discounts that can be proved.** Every price is kept with its dates. A sale is shown as a
  discount only against the lowest price of the 30 days before it (art. 17-bis Codice del consumo,
  Directive 98/6/EC). If there is no such price, or it was not higher, the tag shows a plain price
  and the office sees why.
- **Imports that cannot empty a shop.** A failed page fails the whole import, a full import that
  would remove more than half of the products is refused, and a price like `1.299`, which could be
  either thousands or decimals, is rejected instead of guessed.

| Office | Printing |
| --- | --- |
| ![The list of products](docs/images/products.png) | ![Tags on an A4 sheet](docs/images/print.png) |

## Try it

Download the program for your computer from the
[releases](https://github.com/tironiluca/shelfcast/releases), open the archive, and in its folder run:

```sh
./shelfcast demo      # an invented shop, in the folder "data"
./shelfcast           # http://127.0.0.1:8080
```

The token to sign in is in `data/admin-token`. Open a screen from **Displays**, then change a price in
**Products** and watch it.

The programs are not signed yet, so the system may stop them the first time. On Windows choose "More
info" and "Run anyway"; on macOS run `xattr -d com.apple.quarantine shelfcast`. `SHA256SUMS`, in the
same release, tells whether a download is intact.

## Use it in a shop

The program is one file and needs nothing else. Write a configuration for it, starting from the file in
[examples](examples) for the way your ERP gives its data:

```sh
shelfcast --config shelfcast.toml check   # what the ERP sends and where it goes; saves nothing
shelfcast --config shelfcast.toml         # run
```

| Setting | Default | |
| --- | --- | --- |
| `bind` | `127.0.0.1:8080` | This computer only. `0.0.0.0:8080` lets the screens connect. |
| `data_dir` | `data` | The database and the token. |
| `[erp]` | none | See [docs/connector.md](docs/connector.md). |
| `[backup]` | none | `folder`, and `keep` (14 if missing): one copy of the database a day. |

| Environment variable | |
| --- | --- |
| `SHELFCAST_ADMIN_TOKEN` | The token to sign in. Without it, one is made and kept in `data_dir`. |
| `SHELFCAST_INGEST_TOKEN` | A second token for an ERP that sends its prices. It can do nothing else. |
| `SHELFCAST_CONFIG` | The same as `--config`. |

**Screens.** Make one under **Displays**, copy its link and open it full screen, for example with
`chromium --kiosk <link>`. The link is the only key a screen has: it shows prices and cannot change
them. If the network goes down, the screen keeps the last prices and says how old they are.

**Network.** The service speaks plain HTTP, which suits a network inside the shop. Between shops, or
over the internet, put it behind a proxy with HTTPS, such as Caddy or IIS.

**Backups.** The history of the prices is what proves a discount, and nobody can make it again. Add
this, with a folder on another disk or one that is copied elsewhere:

```toml
[backup]
folder = "D:/Backup/Shelfcast"
```

`shelfcast --config shelfcast.toml backup FILE` makes a copy at once. Both work while the service
runs. Copying the files of `data_dir` by hand does not: the last changes, or all of them, are in a
second file, and the copy can turn out empty.

To restore, stop the service, delete `shelfcast.db`, `shelfcast.db-wal` and `shelfcast.db-shm` from
`data_dir`, all three, and put the copy there with the name `shelfcast.db`. The copy has no passwords
and no token, but it does have the links of the screens.

**Start with the computer.** On Linux, `/etc/systemd/system/shelfcast.service`:

```ini
[Unit]
Description=Shelfcast
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=/opt/shelfcast/shelfcast --config /etc/shelfcast/shelfcast.toml
# Lines such as ERP_SECRET=..., readable by root only.
EnvironmentFile=-/etc/shelfcast/secrets
# With data_dir = "/var/lib/shelfcast" and backups in a folder inside it, to be copied elsewhere:
# the service can write nowhere else.
StateDirectory=shelfcast
DynamicUser=yes
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

On Windows, make a task in Task Scheduler that starts at boot, whether or not a user is logged on,
with the folder of the program in "Start in". It is not a native Windows service yet.

## Build it

You need [Rust](https://rustup.rs) (stable; built with 1.97) and Node.js 22.

```sh
cd web
npm ci
npx ng build

cd ../server
cargo run -- demo
cargo run
```

To work on the UI, keep the service running and use `npx ng serve` in `web`: it reloads by itself and
passes `/api` on to the service.

`cargo build --release`, after `ng build`, makes the program as it is distributed, except on Linux,
where the releases are built for musl so that they run on systems of any age.

A tag such as `v0.1.0`, the same as the version in `server/Cargo.toml`, makes CI prepare a release as
a draft, with the notes from [CHANGELOG.md](CHANGELOG.md).

## How it is made

`server` is Rust (axum, sqlx, tokio) and `web` is Angular. [docs/code.md](docs/code.md) shows the way
through the code and is written for someone who knows C# and SQL and is new to Rust.

## Not there yet

- Electronic shelf labels (e-paper). Each maker has its own gateway; a label would be one more reader
  of the feed the screens use.
- Sales that start and end by themselves. Today the ERP, or a person, changes the price on the day.
- Users with different rights. There is one token for the office.
- A native Windows service and an installer.

## Licence

[MIT](LICENSE). The font inside it, [Archivo](https://github.com/Omnibus-Type/Archivo), is under the
SIL Open Font License 1.1. The licences of the libraries are in `third-party-licenses.txt` in each
release, and at that address in the service.
