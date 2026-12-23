import { HttpErrorResponse } from '@angular/common/http';
import { ChangeDetectionStrategy, Component, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { Router } from '@angular/router';
import { I18n, TextKey } from '../core/i18n';
import { Session } from '../core/session';

@Component({
  selector: 'app-sign-in',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FormsModule],
  template: `
    <main>
      <form (ngSubmit)="signIn()">
        <h1>Shelfcast</h1>
        <label class="field">
          {{ i18n.t('token') }}
          <input
            class="input"
            type="password"
            name="token"
            autocomplete="current-password"
            required
            [(ngModel)]="token"
          />
          <small>{{ i18n.t('tokenHint') }}</small>
        </label>
        @if (error(); as error) {
          <p class="message bad" role="alert">{{ i18n.t(error) }}</p>
        }
        <button class="button primary" [disabled]="busy() || !token().trim()">{{ i18n.t('signIn') }}</button>
      </form>
    </main>
  `,
  styles: `
    main {
      min-height: 100dvh;
      display: grid;
      place-items: center;
      padding: 1rem;
      background: var(--ink);
    }
    form {
      width: min(24rem, 100%);
      display: grid;
      gap: 1.25rem;
      padding: 2rem;
      border-radius: 10px;
      border-bottom: 1.25rem solid var(--sale);
      background: var(--paper);
    }
    .message {
      margin: 0;
    }
  `,
})
export class SignIn {
  protected readonly i18n = inject(I18n);
  private readonly session = inject(Session);
  private readonly router = inject(Router);

  protected readonly token = signal('');
  protected readonly busy = signal(false);
  protected readonly error = signal<TextKey | null>(null);

  protected async signIn(): Promise<void> {
    this.busy.set(true);
    this.error.set(null);
    try {
      await this.session.signIn(this.token().trim());
      await this.router.navigateByUrl('/');
    } catch (error) {
      const wrong = error instanceof HttpErrorResponse && error.status === 401;
      this.error.set(wrong ? 'tokenWrong' : 'offline');
    } finally {
      this.busy.set(false);
    }
  }
}
