/** The JSON of the API. Prices are cents, VAT included. */

export interface Store {
  id: number;
  code: string;
  name: string;
  locale: string;
}

export interface Category {
  name: string;
  products: number;
}

export interface Sale {
  /** Only `valid` may be shown as a discount. */
  status: 'valid' | 'no_history' | 'not_lower';
  prior_cents: number | null;
  prior_days: number | null;
  percent: number;
}

export type QueueReason = 'new' | 'price' | 'details' | 'manual';

export interface ShelfItem {
  ean: string;
  category: string;
  brand: string;
  model: string;
  description: string;
  energy_class: string;
  attributes: Record<string, string>;
  list_cents: number;
  price_cents: number;
  sale: Sale | null;
  queued: QueueReason | null;
}

export interface Page<T> {
  items: T[];
  total: number;
}

export interface PricePeriod {
  list_cents: number;
  sale_cents: number | null;
  valid_from: string;
  valid_to: string | null;
}

export interface Display {
  id: string;
  store_id: number;
  name: string;
  category: string;
  only_on_sale: boolean;
  picked: string[];
  per_page: number;
  rotate_seconds: number;
}

export interface DisplayStatus extends Display {
  connected: number;
}

export interface ScreenContent {
  name: string;
  store: string;
  locale: string;
  per_page: number;
  rotate_seconds: number;
  items: ShelfItem[];
}

/** `code` names a text of the UI; `reason` is the same in English. */
export interface Rejected {
  row: number;
  ean: string | null;
  code: string;
  value?: string;
  reason: string;
}

export interface Report {
  received: number;
  created: number;
  updated: number;
  price_changes: number;
  removed: number;
  rejected_count: number;
  rejected: Rejected[];
  dry_run: boolean;
}

export interface ImportRun {
  id: number;
  source: 'erp' | 'push' | 'csv';
  started_at: string;
  status: 'ok' | 'partial' | 'failed';
  message: string;
  report: Partial<Report>;
}

export interface ErpStatus {
  kind: 'http' | 'sql-server' | 'csv-file' | null;
  every_seconds?: number;
}
