import { HttpClient } from '@angular/common/http';
import { ChangeDetectionStrategy, Component, inject, signal } from '@angular/core';
import { form, FormField, required } from '@angular/forms/signals';
import { firstValueFrom } from 'rxjs';
import { I18n } from '../core/i18n';
import { Store } from '../core/models';
import { errorText, Session } from '../core/session';

const EMPTY = { code: '', name: '', locale: 'it-IT' };

@Component({
  selector: 'app-stores',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FormField],
  template: `
    <div class="page-head">
      <h1>{{ i18n.t('stores') }}</h1>
      <button type="button" class="button primary" (click)="edit(null, dialog)">
        {{ i18n.t('newStore') }}
      </button>
    </div>
    <div class="panel scroll">
      <table>
        <thead>
          <tr>
            <th>{{ i18n.t('name') }}</th>
            <th>{{ i18n.t('code') }}</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          @for (store of session.stores.value(); track store.id) {
            <tr>
              <td>
                <strong>{{ store.name }}</strong>
              </td>
              <td>{{ store.code }}</td>
              <td class="number">
                <button type="button" class="button" (click)="edit(store, dialog)">
                  {{ i18n.t('edit') }}
                </button>
              </td>
            </tr>
          }
        </tbody>
      </table>
    </div>

    <dialog #dialog aria-labelledby="store-title">
      <form novalidate (submit)="save($event, dialog)">
        <h2 id="store-title">{{ i18n.t(editing() ? 'store' : 'newStore') }}</h2>
        <div class="form-grid">
          <label class="field">{{ i18n.t('name') }}<input class="input" [formField]="form.name" /></label>
          <label class="field">
            {{ i18n.t('code') }}
            <input class="input" [formField]="form.code" />
            <small>{{ i18n.t('codeHint') }}</small>
          </label>
          <label class="field wide">
            {{ i18n.t('language') }}
            <select class="input" [formField]="form.locale">
              <option value="it-IT">Italiano</option>
              <option value="en-GB">English</option>
            </select>
          </label>
        </div>
        @if (error()) {
          <p class="message bad" role="alert">{{ error() }}</p>
        }
        <div class="dialog-actions">
          <button class="button primary" [disabled]="form().invalid()">{{ i18n.t('save') }}</button>
          <button type="button" class="button" (click)="dialog.close()">{{ i18n.t('cancel') }}</button>
        </div>
      </form>
    </dialog>
  `,
})
export class Stores {
  protected readonly i18n = inject(I18n);
  protected readonly session = inject(Session);
  private readonly http = inject(HttpClient);

  protected readonly editing = signal<Store | null>(null);
  private readonly draft = signal(EMPTY);
  protected readonly form = form(this.draft, (path) => {
    required(path.name);
    required(path.code);
  });
  protected readonly error = signal('');

  protected edit(store: Store | null, dialog: HTMLDialogElement): void {
    this.editing.set(store);
    this.draft.set(store ? { code: store.code, name: store.name, locale: store.locale } : EMPTY);
    this.error.set('');
    dialog.showModal();
  }

  protected async save(event: Event, dialog: HTMLDialogElement): Promise<void> {
    event.preventDefault();
    if (this.form().invalid()) return;
    const store = this.editing();
    this.error.set('');
    try {
      await firstValueFrom(
        store
          ? this.http.put(`/api/stores/${store.id}`, this.draft())
          : this.http.post('/api/stores', this.draft()),
      );
      this.session.stores.reload();
      dialog.close();
    } catch (error) {
      this.error.set(errorText(error, this.i18n.t('offline')));
    }
  }
}
