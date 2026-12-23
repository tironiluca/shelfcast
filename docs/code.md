# The way through the code

For someone who knows C#, SQL and Angular, and is new to Rust.

## One price, from the ERP to the screen

| Step | Where | In .NET it would be |
| --- | --- | --- |
| 1. A timer, or the button, starts a sync | `App::sync_forever`, `App::sync_erp` in [app.rs](../server/src/app.rs) | `BackgroundService` |
| 2. The connector fetches all the rows as JSON, whatever the ERP | [erp/http.rs](../server/src/erp/http.rs), [erp/sql_server.rs](../server/src/erp/sql_server.rs), [erp/csv_file.rs](../server/src/erp/csv_file.rs) | `HttpClient`, `SqlClient` |
| 3. A row becomes a product with a price | [mapping.rs](../server/src/mapping.rs), with [money.rs](../server/src/money.rs) and [ean.rs](../server/src/ean.rs) | A mapper |
| 4. All of it is saved, or nothing | `apply` in [ingest.rs](../server/src/ingest.rs) | A transaction in a service |
| 5. The open screens are told to look again | `App::notify` | An event |
| 6. Each one gets its products, if they changed | `display_events` in [api.rs](../server/src/api.rs) | SignalR, one way |
| 7. The browser draws them | [screen.ts](../web/src/app/screen/screen.ts), [tag.ts](../web/src/app/tag/tag.ts) | |

Start with the database, because the rules live there:
[0001_init.sql](../server/migrations/0001_init.sql). The view `shelf_item` finds the lowest price of
the 30 days before a sale, and everything that shows a price reads it. Then read
[tests/prices.rs](../server/tests/prices.rs): each test is a rule, told as a small story.

## Reading Rust from C#

| Here | In C# | What is different |
| --- | --- | --- |
| `Option<T>` | `T?` | The compiler makes you handle the missing case. `None` is never a surprise. |
| `Result<T, E>` | Exceptions | An error is a value that is returned. A function that can fail says so in its type. |
| `?` after a call | Letting an exception go up | "If this failed, return the error now". Every place it can happen is visible. |
| `match` | `switch` expression | It must cover every case: add a value to an `enum` and the compiler lists what to update. |
| `enum` with data, such as `Source` in [erp/mod.rs](../server/src/erp/mod.rs) | A base class and its children | One of several shapes, each with its own fields. |
| `trait`, `impl Drop for ScreenGuard` | `interface`, `IDisposable` | `Drop` runs by itself at the end of the scope. There is no `using` to forget. |
| `Arc<App>` | A singleton from the container | Shared between threads, freed when the last user is gone. |
| `#[derive(Deserialize)]` | Attributes and a source generator | The code is made at compile time, without reflection. |
| `async` / `.await` | The same | Nothing runs until it is awaited. `tokio` is the scheduler. |

**Ownership** is the part with no equivalent. A value has one owner. Passing it moves it, and the
old name can no longer be used; `&x` lends it to be read, and `&mut x` lends it to be changed, to one
borrower at a time. That is why `save_offer` takes `db: &mut SqliteConnection`: while it works, the
compiler lets nobody else use the connection. In exchange there is no garbage collector and there are
no data races.

`Option<Option<i64>>` for the sale price looks odd and is worth a stop: `None` is "the ERP said
nothing", `Some(None)` is "the ERP said there is no sale". In C# the two would share a `null`.

## A first change to try

Give the product a field of its own, such as the warranty. (An attribute does the same without any
code: this is for practice.)

1. Add the column, and the view again with it, in a new file, `migrations/0002_warranty.sql`. Never
   edit a migration that has run.
2. Add the field to `Incoming` in `ingest.rs` and to `ShelfItem` in `shelf.rs`, and run `cargo check`.
   The errors are the list of the places that have to fill it.
3. Add it to `Field` and `ALIASES` in `mapping.rs`, so an import can bring it.
4. Draw it in `web/src/app/tag/tag.html`.

## Checks

```sh
cd server
cargo fmt --check
cargo clippy --all-targets -- -D warnings   # the analyzers
cargo test

cd ../web
npx ng test --watch=false
```

One test needs a SQL Server and is skipped unless asked for. CI always runs it.

```sh
docker run -d -p 127.0.0.1:1433:1433 -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD='Choose-1-yourself' \
  mcr.microsoft.com/mssql/server:2022-latest
SHELFCAST_TEST_MSSQL_PASSWORD='Choose-1-yourself' cargo test -- --include-ignored
```
