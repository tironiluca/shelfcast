import { ChangeDetectionStrategy, Component, inject } from '@angular/core';
import { Router, RouterLink, RouterLinkActive, RouterOutlet } from '@angular/router';
import { I18n, Language, TextKey } from '../core/i18n';
import { Session } from '../core/session';

@Component({
  selector: 'app-shell',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [RouterOutlet, RouterLink, RouterLinkActive],
  template: `
    <header>
      <a class="logo" routerLink="/">Shelfcast</a>
      <nav>
        @for (link of links; track link) {
          <a [routerLink]="'/' + link" routerLinkActive="active" ariaCurrentWhenActive="page">{{
            i18n.t(link)
          }}</a>
        }
      </nav>
      <div class="who">
        @if (session.stores.hasValue() && session.stores.value().length > 1) {
          <select [attr.aria-label]="i18n.t('store')" (change)="session.choose(+$any($event.target).value)">
            @for (store of session.stores.value(); track store.id) {
              <option [value]="store.id" [selected]="store.id === session.storeId()">{{ store.name }}</option>
            }
          </select>
        }
        <button type="button" (click)="i18n.use(other())">{{ other().toUpperCase() }}</button>
        <button type="button" (click)="signOut()">{{ i18n.t('signOut') }}</button>
      </div>
    </header>
    <main>
      @if (session.stores.error()) {
        <p class="message bad" role="alert">{{ i18n.t('offline') }}</p>
      } @else if (session.store()) {
        <router-outlet />
      }
    </main>
  `,
  styleUrl: './shell.scss',
})
export class Shell {
  protected readonly i18n = inject(I18n);
  protected readonly session = inject(Session);
  private readonly router = inject(Router);

  protected readonly links = ['products', 'print', 'displays', 'imports', 'stores'] satisfies TextKey[];

  protected other(): Language {
    return this.i18n.language() === 'it' ? 'en' : 'it';
  }

  protected signOut(): void {
    this.session.signOut();
    void this.router.navigateByUrl('/sign-in');
  }
}
