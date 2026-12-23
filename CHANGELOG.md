# Changes

## 0.1.0

The first version.

- Reads prices from any ERP that has a JSON web service, a SQL Server database or an export to a file, or that can send them. `shelfcast check` helps to write the configuration.
- Keeps the history of every price, and shows a sale as a discount only against the lowest price of the 30 days before it.
- Shop screens in any browser, which change as soon as the price does and keep the last prices when the network is down.
- Printed tags in three sizes, with a list of those to print again.
- Backups while the service runs, by hand or once a day.
- One program for Windows, Linux and macOS, with the back office in Italian and English.

It has not been used with a real ERP yet: see [issue 1](https://github.com/tironiluca/shelfcast/issues/1).
