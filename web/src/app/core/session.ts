import { HttpClient, httpResource, HttpErrorResponse, HttpInterceptorFn } from '@angular/common/http';
import { computed, inject, Injectable, signal } from '@angular/core';
import { CanActivateFn, Router } from '@angular/router';
import { catchError, firstValueFrom, throwError } from 'rxjs';
import { Store } from './models';

const TOKEN = 'shelfcast.token';
const STORE = 'shelfcast.store';

/** Who is working (the token) and where (the store). */
@Injectable({ providedIn: 'root' })
export class Session {
  private readonly http = inject(HttpClient);

  readonly token = signal(localStorage.getItem(TOKEN));
  readonly stores = httpResource<Store[]>(() => (this.token() ? '/api/stores' : undefined), {
    defaultValue: [],
  });
  private readonly chosen = signal(Number(localStorage.getItem(STORE)));
  /** Undefined only until the stores are there. */
  readonly store = computed<Store | undefined>(() => {
    const stores = this.stores.hasValue() ? this.stores.value() : [];
    return stores.find((store) => store.id === this.chosen()) ?? stores[0];
  });
  readonly storeId = computed(() => this.store()?.id);

  choose(id: number): void {
    localStorage.setItem(STORE, String(id));
    this.chosen.set(id);
  }

  async signIn(token: string): Promise<void> {
    const headers = { Authorization: `Bearer ${token}` };
    await firstValueFrom(this.http.get('/api/session', { headers }));
    localStorage.setItem(TOKEN, token);
    this.token.set(token);
  }

  signOut(): void {
    localStorage.removeItem(TOKEN);
    this.token.set(null);
  }
}

export const authenticate: HttpInterceptorFn = (request, next) => {
  if (request.headers.has('Authorization')) return next(request);
  const session = inject(Session);
  const router = inject(Router);
  const token = session.token();
  const authorized = token ? request.clone({ setHeaders: { Authorization: `Bearer ${token}` } }) : request;
  return next(authorized).pipe(
    catchError((error: unknown) => {
      if (error instanceof HttpErrorResponse && error.status === 401) {
        session.signOut();
        void router.navigateByUrl('/sign-in');
      }
      return throwError(() => error);
    }),
  );
};

export const signedIn: CanActivateFn = () => {
  return inject(Session).token() !== null || inject(Router).parseUrl('/sign-in');
};

/** What to tell the user: the API writes its 4xx messages for them. */
export function errorText(error: unknown, fallback: string): string {
  if (error instanceof HttpErrorResponse && typeof error.error?.error === 'string') {
    return error.error.error;
  }
  return fallback;
}
