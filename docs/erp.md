# Connecting an ERP

Shelfcast needs a barcode, a name and a price. It gets them in one of three ways, or the ERP sends
them.

| ERP | Start from | How | Tested with |
| --- | --- | --- | --- |
| SAP Business One | [sap-business-one.toml](../examples/sap-business-one.toml) | Service Layer | A simulated server |
| SAP S/4HANA, ECC | [sap-s4hana.toml](../examples/sap-s4hana.toml) | OData view | A simulated server |
| JD Edwards EnterpriseOne | [jd-edwards.toml](../examples/jd-edwards.toml) | Orchestration | A simulated server |
| Zucchetti on premises | [zucchetti-sql-server.toml](../examples/zucchetti-sql-server.toml) | SQL view | SQL Server 2022, with an invented table |
| Fatture in Cloud | [fatture-in-cloud.toml](../examples/fatture-in-cloud.toml) | API v2 | A simulated server |
| Any other | [csv-export.toml](../examples/csv-export.toml) | Exported file | Sample files |

**None has run against a real installation yet.** Expect to adjust names and addresses, and make the
first attempt on a copy of the data:

```toml
data_dir = "trial"
```

```sh
shelfcast --config shelfcast.toml sync
```

This reads the ERP once and prints how many products arrived, and which rows were rejected and why.
Delete the folder and repeat until it is right.

Passwords are never written in the file. `secret_env = "SAP_PASSWORD"` means "read the environment
variable SAP_PASSWORD".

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

## `http`: SAP, JD Edwards, Fatture in Cloud, any REST or OData service

| | |
| --- | --- |
| `url` | With its query. |
| `method`, `body` | `GET` if missing. With `POST`, `body` is sent as JSON. |
| `headers` | `{ Name = "value" }` |
| `auth` | `{ kind = "bearer", secret_env }`, `{ kind = "basic", user, secret_env }`, `{ kind = "header", name, secret_env }`, `{ kind = "sap-b1", company, user, secret_env }` |
| `items` | Where the list is in the answer. Empty if the answer is the list. |
| `paging` | `{ kind = "next-link", path }`, `{ kind = "page", param, size_param, size, last_page }`, `{ kind = "offset", param, size_param, size }` |
| `ca_file` | The certificate authority of an internal server, in PEM. |

Redirects are not followed, and a next page on another server is refused, so that the password does
not leave with them.

## `sql-server`: Zucchetti and others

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

For SAP Integration Suite, a job of the ERP, or a script. Set `SHELFCAST_INGEST_TOKEN` and leave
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
