import {
  ChangeDetectionStrategy,
  Component,
  computed,
  DestroyRef,
  effect,
  inject,
  input,
  linkedSignal,
  signal,
} from '@angular/core';
import { textIn, TextKey } from '../core/i18n';
import { ScreenContent } from '../core/models';
import { Tag } from '../tag/tag';
import { gridFor } from './layout';

/** The service pings every 15 s: with nothing for this long the connection is dead. */
const SILENCE = 40_000;
const RETRY = 5_000;

interface Saved {
  content: ScreenContent;
  at: number;
}

/** What hangs in the shop. It must keep going alone for months, so it never waits for anyone. */
@Component({
  selector: 'app-screen',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [Tag],
  templateUrl: './screen.html',
  styleUrl: './screen.scss',
})
export class Screen {
  readonly id = input.required<string>();

  /** Kept in the browser, so a screen that restarts while the service is down is not blank. */
  private readonly saved = linkedSignal<Saved | null>(() => read(this.id()));
  protected readonly content = computed(() => this.saved()?.content);
  protected readonly online = signal(true);
  protected readonly deleted = signal(false);

  private readonly viewport = signal({ width: innerWidth, height: innerHeight });
  protected readonly grid = computed(() => {
    const { width, height } = this.viewport();
    return gridFor(this.content()?.per_page ?? 1, width, height);
  });
  private readonly pages = computed(() => {
    const content = this.content();
    if (!content) return [];
    return Array.from({ length: Math.ceil(content.items.length / content.per_page) }, (_, i) =>
      content.items.slice(i * content.per_page, (i + 1) * content.per_page),
    );
  });
  private readonly turn = signal(0);
  protected readonly pageCount = computed(() => this.pages().length);
  protected readonly pageIndex = computed(() => (this.pageCount() ? this.turn() % this.pageCount() : 0));
  protected readonly items = computed(() => this.pages()[this.pageIndex()] ?? []);
  private readonly rotateSeconds = computed(() => this.content()?.rotate_seconds ?? 10);

  protected readonly locale = computed(() => this.content()?.locale ?? navigator.language);
  protected readonly staleSince = computed(() => {
    const saved = this.saved();
    if (this.online() || !saved) return '';
    return new Date(saved.at).toLocaleString(this.locale(), { timeStyle: 'short', dateStyle: 'short' });
  });

  constructor() {
    const resize = () => this.viewport.set({ width: innerWidth, height: innerHeight });
    addEventListener('resize', resize);
    inject(DestroyRef).onDestroy(() => removeEventListener('resize', resize));

    effect((onCleanup) => {
      const timer = setInterval(() => this.turn.update((turn) => turn + 1), this.rotateSeconds() * 1000);
      onCleanup(() => clearInterval(timer));
    });
    effect((onCleanup) => onCleanup(this.connect(this.id())));
    this.keepAwake();
  }

  private connect(id: string): () => void {
    const url = `/api/public/displays/${encodeURIComponent(id)}/events`;
    let source: EventSource;
    let watchdog: ReturnType<typeof setTimeout>;
    let stopped = false;

    const alive = () => {
      this.online.set(true);
      clearTimeout(watchdog);
      watchdog = setTimeout(retry, SILENCE);
    };
    const open = () => {
      source = new EventSource(url);
      watchdog = setTimeout(retry, SILENCE);
      source.addEventListener('ping', () => {
        alive();
        this.saved.update((saved) => saved && { ...saved, at: Date.now() });
      });
      source.addEventListener('content', (event: MessageEvent<string>) => {
        alive();
        this.deleted.set(false);
        const saved: Saved = { content: JSON.parse(event.data), at: Date.now() };
        this.saved.set(saved);
        write(id, saved);
      });
      source.addEventListener('deleted', () => void retry());
      source.onerror = () => {
        this.online.set(false);
        // Otherwise the browser is already trying again by itself.
        if (source.readyState === EventSource.CLOSED) void retry();
      };
    };
    const retry = async () => {
      source.close();
      clearTimeout(watchdog);
      this.online.set(false);
      if (await isGone(url)) {
        this.deleted.set(true);
        this.saved.set(null);
        write(id, null);
      }
      if (!stopped) watchdog = setTimeout(open, RETRY);
    };
    open();
    return () => {
      stopped = true;
      source.close();
      clearTimeout(watchdog);
    };
  }

  private keepAwake(): void {
    // The browser lets the lock go when the page is hidden, and does without it on http.
    const lock = () => {
      if (document.visibilityState === 'visible')
        navigator.wakeLock?.request('screen').catch(() => undefined);
    };
    lock();
    document.addEventListener('visibilitychange', lock);
    inject(DestroyRef).onDestroy(() => document.removeEventListener('visibilitychange', lock));
  }

  protected t(key: TextKey, params?: Record<string, string | number>): string {
    return textIn(this.locale(), key, params);
  }
}

/** EventSource does not say why it failed, so ask. */
async function isGone(url: string): Promise<boolean> {
  const abort = new AbortController();
  try {
    const response = await fetch(url, { signal: abort.signal });
    return response.status === 404;
  } catch {
    return false;
  } finally {
    abort.abort();
  }
}

const key = (id: string) => `shelfcast.screen.${id}`;

function read(id: string): Saved | null {
  try {
    return JSON.parse(localStorage.getItem(key(id)) ?? 'null');
  } catch {
    return null;
  }
}

function write(id: string, saved: Saved | null): void {
  try {
    if (saved) localStorage.setItem(key(id), JSON.stringify(saved));
    else localStorage.removeItem(key(id));
  } catch {
    // Full or not allowed: the screen works all the same.
  }
}
