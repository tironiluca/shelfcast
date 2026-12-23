# The connector

There is one connector and it knows no ERP. It needs a barcode, a name and a price, and it takes them
in whichever way your ERP can give them:

| The ERP has | Use | Start from |
| --- | --- | --- |
| A web API that answers with JSON: REST, OData, an orchestration | `http` | [http.toml](../examples/http.toml) |
| A SQL Server database you can read | `sql-server` | [sql-server.toml](../examples/sql-server.toml) |
| An export to a file, on a schedule | `csv-file` | [csv-file.toml](../examples/csv-file.toml) |
| A way to call a web address when something changes | Push | [push.toml](../examples/push.toml) |

For an ERP on another database, such as Oracle, Db2 or PostgreSQL, or one that only speaks SOAP, use
an export or a small job that pushes.

## Connecting an ERP for the first time

**1. Say where the data is**, in `shelfcast.toml`, with no mapping yet. For example:

```toml
[erp]
mode = "full"

[erp.source]
kind = "http"
url = "https://erp.example.com/v9/articles"
auth = { kind = "bearer", secret_env = "ERP_SECRET" }
items = "result.articles"
```

Secrets are never written in the file. `secret_env = "ERP_SECRET"` means "read the environment
variable ERP_SECRET".

**2. Look at what arrives.** This saves nothing:

```
$ shelfcast --config shelfcast.toml check
2 rows

Column                Example                           Goes to
gtin.unit             4006381333931
txt.it                Forno Alba 60
cost                  180.5
prices[list=PUB].val  399,00
prices[list=PRO].val  349,00

MISSING: say which column is ean, under [erp.mapping.fields]

MISSING: say which column is list_price, under [erp.mapping.fields]

A sync now: 0 new products, 0 updated, 0 prices set, 0 removed; rows rejected: 2
  row 1: there is no barcode
  row 2: there is no barcode
```

**3. Say what each column is**, copying the names as they are shown, and check again until nothing is
missing and the rows that are rejected are the right ones, such as services without a barcode:

```toml
[erp.mapping.fields]
ean = "gtin.unit"
model = "txt.it"
list_price = "prices[list=PUB].val"
sale_price = "prices[list=PRO].val"
```

```
$ shelfcast --config shelfcast.toml check
2 rows

Column                Example                           Goes to
gtin.unit             4006381333931                     ean
txt.it                Forno Alba 60                     model
cost                  180.5
prices[list=PUB].val  399,00                            list_price
prices[list=PRO].val  349,00                            sale_price

A sync now: 1 new products, 0 updated, 1 prices set, 0 removed; rows rejected: 1
  row 2: there is no barcode
```

**4. Start the service.** From here on it reads by itself.

### Starting points for some ERPs

[examples/erp](../examples/erp) has files for SAP Business One, SAP S/4HANA, JD Edwards EnterpriseOne
and Fatture in Cloud. They are only configuration, written from the documentation of each and tested
against simulated servers. **None has been tried on a real installation**: use `check` as above, and
expect to change names and addresses.

## Timing and what a sync removes

```toml
[erp]
every_seconds = 900   # 300 if missing; 0 means only when someone asks
mode = "full"         # or "delta", if missing
```

- `full`: the rows are the whole catalogue. A product that is no longer there leaves the shelf. Its
  price history stays.
- `delta`: the rows are changes. Nothing is removed.

A full import is refused when it would remove more than half of the products of a store, and more than
ten. If that is what you want, run `shelfcast sync --force` once. A row that is rejected does not
remove its product.

## Which column is what

Names in the first two columns are recognised as they are, whatever their case, spaces or
punctuation. Any other goes under `[erp.mapping.fields]`.

| Field | Also recognised | |
| --- | --- | --- |
| `ean` | gtin, barcode, codice a barre | Required. 8, 12, 13 or 14 digits, with a right check digit. |
| `list_price` | price, prezzo, prezzo listino, prezzo vendita | Required the first time. |
| `sale_price` | prezzo offerta, offerta, prezzo promo, promo | See below. |
| `store` | store code, negozio, punto vendita, filiale | The code under **Stores**. Without it, every store. |
| `category` | categoria, reparto | |
| `brand` | marca, marchio | |
| `model` | modello | |
| `description` | descrizione | |
| `energy_class` | classe energetica | A to G. |
| `vat_rate` | vat, iva, aliquota iva | For net prices. |

```toml
[erp.mapping.fields]
ean = "BarCode"
list_price = "ItemPrices[PriceList=1].Price"   # inside a list, by the value of a key
brand = "details.maker"                        # inside an object
model = "names[0]"                             # by position

[erp.mapping.attributes]
"Capacità" = "U_Capacity"                      # label on the tag = column
```

Columns that are not mentioned are ignored. This is deliberate: the same row often has the purchase
cost, and that must not reach a screen.

**A field that is missing is left as it was. A field that is empty is cleared.** So an ERP that knows
nothing about sales does not end the ones entered by hand, and an ERP that does ends a sale by sending
it empty or zero.

## Prices

```toml
[erp.mapping]
prices_include_vat = false   # true if missing
default_vat_rate = 22.0      # when the row has no rate of its own
decimal = "comma"            # or "point"; if missing it is worked out for each price
```

A price is kept in cents with VAT. VAT is added before rounding, and rounding happens once.

Without `decimal`, a price such as `1.299` is rejected, because it could be 1299 or 1.30. An ERP that
sends numbers, not text, does not have this problem.

### The first days

A discount is shown against the lowest price of the 30 days before it. Shelfcast only knows the prices
it has seen, so a sale that was already running at the first sync has nothing to be compared with, and
its tag shows a plain price. **Start the sync at least 30 days before the first sale you want to
announce.** With a shorter history the comparison uses the days there are; whether that is enough is
for you to check.

## `http`: any service that answers with JSON

| | |
| --- | --- |
| `url` | With its query. |
| `method`, `body` | `GET` if missing. With `POST`, `body` is sent as JSON. |
| `headers` | `{ Name = "value" }` |
| `auth` | `{ kind = "bearer", secret_env }`, `{ kind = "basic", user, secret_env }`, `{ kind = "header", name, secret_env }`, or `login`: see below. |
| `items` | Where the list is in the answer. Empty if the answer is the list. |
| `paging` | `{ kind = "next-link", path }`, `{ kind = "page", param, size_param, size }`, `{ kind = "offset", param, size_param, size }`, `{ kind = "cursor", param, path }` |
| `ca_file` | The certificate authority of an internal server, in PEM. |

`page` starts from 1; add `first = 0` if the first page is 0. It stops at a page that is not full, or at
the number found in the answer at `last_page`, if you give one.

`login` sends a request before the others, for a service that wants a session or a token. `{secret}`
stands for the secret:

```toml
# A session: the cookies are kept.
auth = { kind = "login", url = "Login", body = { user = "x", password = "{secret}" }, secret_env = "ERP_SECRET" }

# OAuth 2 with client credentials: a form, and a token in the answer.
[erp.source.auth]
kind = "login"
url = "https://login.example.com/oauth2/token"
form = true
body = { grant_type = "client_credentials", client_id = "x", client_secret = "{secret}" }
token = "access_token"
# token_header = "X-Session"   # if it does not go in Authorization: Bearer
secret_env = "ERP_SECRET"
```

Redirects are not followed, and a next page on another server is refused, so that the password does
not leave with them.

## `sql-server`: an ERP on SQL Server

| | |
| --- | --- |
| `host`, `port` | 1433 if missing. |
| `database`, `user`, `secret_env` | A SQL Server login. Windows authentication is not supported. |
| `query` | Its columns are the row. |
| `encrypt` | `true` if missing. |
| `ca_file`, `trust_server_certificate` | One of the two, when the certificate is not a public one. |

Read a view made for this and give the login `SELECT` on nothing else: the example has the statements.

## `csv-file`: everything else

`path`, and `delimiter` if it is not found by itself. A file that changed in the last three seconds is
left alone until it settles, so an export is not read half written. UTF-8 and Windows-1252 both work.

## When the ERP sends

For a job of the ERP, an integration platform, or a script. Set `SHELFCAST_INGEST_TOKEN` and leave
`[erp.source]` out. `[erp.mapping]` still applies, so the ERP can use its own names and net prices.

```sh
curl http://shelfcast:8080/api/ingest \
  -H "Authorization: Bearer $SHELFCAST_INGEST_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
        "mode": "delta",
        "items": [
          { "ean": "4006381333931", "store": "MAIN", "category": "Lavatrici", "brand": "Nordvik",
            "model": "Fjord 11", "list_price": 749.00 },
          { "ean": "2000000010007", "sale_price": null },
          { "ean": "2000000010015", "list_price": 479.00 }
        ]
      }'
```

The first item is a new product. The second ends a sale and changes nothing else. The third has a
wrong barcode. With the demo shop, the answer is:

```json
{
  "received": 3, "created": 1, "updated": 0, "price_changes": 3, "removed": 0, "dry_run": false,
  "rejected_count": 1,
  "rejected": [
    { "row": 3, "ean": null, "code": "barcode_check_digit", "value": "2000000010015",
      "reason": "'2000000010015' has a wrong check digit" }
  ]
}
```

`price_changes` counts a product once for each store: the sale ended in both.

Rejected rows do not stop the others, so check `rejected_count` and not only the HTTP status. Sending
the same thing twice changes nothing the second time. `"mode": "full"` works here too, with all the
products in one request of at most 64 MB.
