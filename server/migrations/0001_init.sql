-- Conventions
--   * Money is an INTEGER number of cents, VAT included: what the customer pays.
--   * Timestamps are UTC text, 'YYYY-MM-DDTHH:MM:SSZ', so they sort and compare as strings.
--   * A price belongs to a store. The product itself (texts, attributes) is shared.

CREATE TABLE store (
    id     INTEGER PRIMARY KEY,
    code   TEXT NOT NULL UNIQUE COLLATE NOCASE,   -- the code the ERP uses
    name   TEXT NOT NULL,
    locale TEXT NOT NULL DEFAULT 'it-IT'          -- language of its tags and screens
) STRICT;

INSERT INTO store (code, name) VALUES ('MAIN', 'Main store');

CREATE TABLE product (
    ean          TEXT PRIMARY KEY CHECK (length(ean) IN (8, 13, 14)),
    category     TEXT NOT NULL DEFAULT '' COLLATE NOCASE,
    brand        TEXT NOT NULL DEFAULT '' COLLATE NOCASE,
    model        TEXT NOT NULL DEFAULT '' COLLATE NOCASE,
    description  TEXT NOT NULL DEFAULT '',
    energy_class TEXT NOT NULL DEFAULT '',
    attributes   TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(attributes)),
    updated_at   TEXT NOT NULL
) STRICT;

CREATE INDEX product_category ON product (category, brand, model);

-- The current price of a product in a store.
CREATE TABLE offer (
    store_id        INTEGER NOT NULL REFERENCES store (id),
    ean             TEXT    NOT NULL REFERENCES product (ean) ON DELETE CASCADE,
    list_cents      INTEGER NOT NULL CHECK (list_cents > 0),
    sale_cents      INTEGER CHECK (sale_cents > 0 AND sale_cents < list_cents),
    -- When the running reduction was first applied. It does not move when the discount
    -- deepens without interruption, because the prior price is anchored to the first cut.
    reduction_since TEXT,
    active          INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    PRIMARY KEY (store_id, ean),
    CHECK ((sale_cents IS NULL) = (reduction_since IS NULL))
) STRICT, WITHOUT ROWID;

CREATE INDEX offer_ean ON offer (ean);

-- Every price that was ever on the shelf, as half-open intervals [valid_from, valid_to).
CREATE TABLE price_period (
    id         INTEGER PRIMARY KEY,
    store_id   INTEGER NOT NULL,
    ean        TEXT    NOT NULL,
    list_cents INTEGER NOT NULL,
    sale_cents INTEGER,
    valid_from TEXT    NOT NULL,
    valid_to   TEXT CHECK (valid_to > valid_from),
    FOREIGN KEY (store_id, ean) REFERENCES offer (store_id, ean) ON DELETE CASCADE
) STRICT;

CREATE INDEX price_period_lookup ON price_period (store_id, ean, valid_from);
CREATE UNIQUE INDEX price_period_one_open ON price_period (store_id, ean) WHERE valid_to IS NULL;

-- Tags that no longer match the shelf price and have to be printed again.
CREATE TABLE print_queue (
    store_id  INTEGER NOT NULL,
    ean       TEXT    NOT NULL,
    reason    TEXT    NOT NULL CHECK (reason IN ('new', 'price', 'details', 'manual')),
    queued_at TEXT    NOT NULL,
    PRIMARY KEY (store_id, ean),
    FOREIGN KEY (store_id, ean) REFERENCES offer (store_id, ean) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TABLE display (
    id             TEXT PRIMARY KEY,              -- random; knowing it is what lets a screen connect
    store_id       INTEGER NOT NULL REFERENCES store (id),
    name           TEXT NOT NULL,
    category       TEXT NOT NULL DEFAULT '',      -- '' = every category
    only_on_sale   INTEGER NOT NULL DEFAULT 0 CHECK (only_on_sale IN (0, 1)),
    picked         TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(picked)),  -- EANs; overrides the filters
    per_page       INTEGER NOT NULL DEFAULT 6 CHECK (per_page BETWEEN 1 AND 12),
    rotate_seconds INTEGER NOT NULL DEFAULT 10 CHECK (rotate_seconds BETWEEN 3 AND 3600)
) STRICT;

CREATE TABLE import_run (
    id          INTEGER PRIMARY KEY,
    source      TEXT NOT NULL,
    started_at  TEXT NOT NULL,
    status      TEXT NOT NULL CHECK (status IN ('ok', 'partial', 'failed')),
    message     TEXT NOT NULL DEFAULT '',
    report      TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(report))
) STRICT;

-- What a tag or a screen shows, one row per store and product.
-- prior_cents is the lowest price actually charged in the 30 days BEFORE the reduction started
-- (Directive 98/6/EC art. 6a; in Italy art. 17-bis Codice del consumo). It is NULL when there is
-- no history to prove it, and then nothing may present the price as a discount.
CREATE VIEW shelf_item AS
SELECT o.store_id,
       p.ean, p.category, p.brand, p.model, p.description, p.energy_class, p.attributes,
       o.list_cents, o.sale_cents, o.reduction_since,
       COALESCE(o.sale_cents, o.list_cents) AS price_cents,
       (SELECT MIN(COALESCE(h.sale_cents, h.list_cents))
          FROM price_period h
         WHERE h.store_id = o.store_id AND h.ean = o.ean
           AND h.valid_from < o.reduction_since
           AND (h.valid_to IS NULL
                OR h.valid_to > strftime('%Y-%m-%dT%H:%M:%SZ', o.reduction_since, '-30 days'))
       ) AS prior_cents,
       -- How many of those 30 days the history covers.
       (SELECT CAST(julianday(o.reduction_since)
                    - MAX(julianday(MIN(h.valid_from)), julianday(o.reduction_since, '-30 days'))
                    AS INTEGER)
          FROM price_period h
         WHERE h.store_id = o.store_id AND h.ean = o.ean
           AND h.valid_from < o.reduction_since
           AND (h.valid_to IS NULL
                OR h.valid_to > strftime('%Y-%m-%dT%H:%M:%SZ', o.reduction_since, '-30 days'))
       ) AS prior_days
  FROM offer o
  JOIN product p ON p.ean = o.ean
 WHERE o.active = 1;
