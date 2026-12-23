import { HttpClient, httpResource } from '@angular/common/http';
import {
  afterNextRender,
  ChangeDetectionStrategy,
  Component,
  computed,
  ElementRef,
  inject,
  input,
  linkedSignal,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { form, FormField, max, min, required } from '@angular/forms/signals';
import { firstValueFrom } from 'rxjs';
import { I18n } from '../core/i18n';
import { Category, Display } from '../core/models';
import { errorText, Session } from '../core/session';

@Component({
  selector: 'app-display-editor',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FormField],
  template: `
    <dialog #dialog (close)="closed.emit(changed)" aria-labelledby="display-title">
      <form novalidate (submit)="save($event)">
        <h2 id="display-title">{{ i18n.t(display() ? 'editDisplay' : 'newDisplay') }}</h2>
        <div class="form-grid">
          <label class="field wide"
            >{{ i18n.t('name') }}<input class="input" [formField]="form.name"
          /></label>
          <label class="field">
            {{ i18n.t('category') }}
            <select class="input" [formField]="form.category">
              <option value="">{{ i18n.t('allCategories') }}</option>
              @for (name of categories(); track name) {
                <option [value]="name">{{ name }}</option>
              }
            </select>
          </label>
          <label class="field">
            {{ i18n.t('perPage') }}
            <input class="input" type="number" [formField]="form.perPage" />
          </label>
          <label class="field">
            {{ i18n.t('rotate') }}
            <input class="input" type="number" [formField]="form.rotate" />
          </label>
          <label class="check wide"
            ><input type="checkbox" [formField]="form.onSale" /> {{ i18n.t('onlyOnSale') }}</label
          >
          <label class="field wide">
            {{ i18n.t('picked') }}
            <textarea class="input" rows="3" [formField]="form.picked"></textarea>
            <small>{{ i18n.t('pickedHint') }}</small>
          </label>
        </div>
        @if (error()) {
          <p class="message bad" role="alert">{{ error() }}</p>
        }
        <div class="dialog-actions">
          <button class="button primary" [disabled]="busy() || form().invalid()">{{ i18n.t('save') }}</button>
          <button type="button" class="button" (click)="dialog.close()">{{ i18n.t('cancel') }}</button>
        </div>
      </form>
    </dialog>
  `,
})
export class DisplayEditor {
  protected readonly i18n = inject(I18n);
  private readonly session = inject(Session);
  private readonly http = inject(HttpClient);

  readonly display = input.required<Display | null>();
  readonly closed = output<boolean>();
  protected changed = false;
  private readonly dialog = viewChild.required<ElementRef<HTMLDialogElement>>('dialog');

  private readonly draft = linkedSignal(() => {
    const display = this.display();
    return {
      name: display?.name ?? '',
      category: display?.category ?? '',
      onSale: display?.only_on_sale ?? false,
      perPage: display?.per_page ?? 6,
      rotate: display?.rotate_seconds ?? 10,
      picked: display?.picked.join('\n') ?? '',
    };
  });
  protected readonly form = form(this.draft, (path) => {
    required(path.name);
    min(path.perPage, 1);
    max(path.perPage, 12);
    min(path.rotate, 3);
    max(path.rotate, 3600);
  });

  private readonly stored = httpResource<Category[]>(() => ({
    url: '/api/categories',
    params: { store: this.session.storeId()! },
  }));
  /** With the one of this display, even when it has no products today. */
  protected readonly categories = computed(() => {
    const names = this.stored.hasValue() ? this.stored.value().map((category) => category.name) : [];
    const own = this.display()?.category;
    return own && !names.includes(own) ? [own, ...names] : names;
  });
  protected readonly busy = signal(false);
  protected readonly error = signal('');

  constructor() {
    afterNextRender(() => this.dialog().nativeElement.showModal());
  }

  protected async save(event: Event): Promise<void> {
    event.preventDefault();
    if (this.form().invalid()) return;
    const { name, category, onSale, perPage, rotate, picked } = this.draft();
    const display = this.display();
    const body: Omit<Display, 'id'> = {
      store_id: display?.store_id ?? this.session.storeId()!,
      name,
      category,
      only_on_sale: onSale,
      picked: picked.split(/\s+/).filter(Boolean),
      per_page: perPage,
      rotate_seconds: rotate,
    };
    this.busy.set(true);
    this.error.set('');
    try {
      await firstValueFrom(
        display ? this.http.put(`/api/displays/${display.id}`, body) : this.http.post('/api/displays', body),
      );
      this.changed = true;
      this.dialog().nativeElement.close();
    } catch (error) {
      this.error.set(errorText(error, this.i18n.t('offline')));
    } finally {
      this.busy.set(false);
    }
  }
}
