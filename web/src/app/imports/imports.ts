import { NgTemplateOutlet } from '@angular/common';
import { HttpClient, httpResource } from '@angular/common/http';
import { ChangeDetectionStrategy, Component, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { firstValueFrom } from 'rxjs';
import { I18n } from '../core/i18n';
import { ErpStatus, ImportRun, Report } from '../core/models';
import { errorText, Session } from '../core/session';

@Component({
  selector: 'app-imports',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FormsModule, NgTemplateOutlet],
  templateUrl: './imports.html',
  styleUrl: './imports.scss',
})
export class Imports {
  protected readonly i18n = inject(I18n);
  protected readonly session = inject(Session);
  private readonly http = inject(HttpClient);

  protected readonly erp = httpResource<ErpStatus>(() => '/api/erp');
  protected readonly runs = httpResource<ImportRun[]>(() => '/api/imports');

  protected readonly file = signal<File | null>(null);
  protected readonly category = signal('');
  protected readonly store = signal('');
  protected readonly decimal = signal<'auto' | 'comma' | 'point'>('auto');
  protected readonly decimals = ['auto', 'comma', 'point'] as const;
  protected readonly full = signal(false);
  protected readonly ignored = signal<string[]>([]);
  protected readonly kept = signal<ReadonlySet<string>>(new Set());

  /** The outcome of the last preview, import or sync. */
  protected readonly report = signal<Report | null>(null);
  protected readonly reportIsCsv = signal(false);
  protected readonly error = signal('');
  protected readonly busy = signal(false);

  protected choose(files: FileList | null): void {
    this.file.set(files?.[0] ?? null);
    this.kept.set(new Set());
    this.ignored.set([]);
    this.report.set(null);
    this.error.set('');
    if (this.file()) void this.upload(true);
  }

  protected keep(column: string): void {
    this.kept.update((kept) => {
      const next = new Set(kept);
      if (!next.delete(column)) next.add(column);
      return next;
    });
  }

  protected async upload(dryRun: boolean): Promise<void> {
    await this.run(async () => {
      const { report, ignored_columns } = await firstValueFrom(
        this.http.post<{ report: Report; ignored_columns: string[] }>('/api/imports/csv', this.file(), {
          params: {
            category: this.category().trim(),
            store: this.store(),
            decimal: this.decimal(),
            mode: this.full() ? 'full' : 'delta',
            attributes: JSON.stringify([...this.kept()]),
            dry_run: dryRun,
          },
        }),
      );
      this.report.set(report);
      this.reportIsCsv.set(true);
      this.ignored.set(dryRun ? [...new Set([...this.ignored(), ...ignored_columns])] : []);
      if (!dryRun) this.file.set(null);
    });
  }

  protected async sync(): Promise<void> {
    await this.run(async () => {
      this.report.set(await firstValueFrom(this.http.post<Report>('/api/erp/sync', null)));
      this.reportIsCsv.set(false);
    });
  }

  private async run(action: () => Promise<void>): Promise<void> {
    this.busy.set(true);
    this.error.set('');
    this.report.set(null);
    try {
      await action();
    } catch (error) {
      this.error.set(errorText(error, this.i18n.t('offline')));
    } finally {
      this.busy.set(false);
      this.runs.reload();
    }
  }

  protected summary(report: Partial<Report>): string {
    const parts = [
      [report.created, 'created'],
      [report.updated, 'updated'],
      [report.price_changes, 'priceChanges'],
      [report.removed, 'removed'],
      [report.rejected_count, 'rejected'],
    ] as const;
    const shown = parts.filter(([count]) => count).map(([count, key]) => `${count} ${this.i18n.t(key)}`);
    return shown.join(', ') || this.i18n.t('nothingChanged');
  }

  protected time(value: string): string {
    return new Date(value).toLocaleString(this.i18n.locale(), { dateStyle: 'medium', timeStyle: 'short' });
  }

  protected minutes(seconds: number): string {
    return (seconds / 60).toLocaleString(this.i18n.locale(), { maximumFractionDigits: 1 });
  }
}
