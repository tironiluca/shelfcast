import { Routes } from '@angular/router';
import { signedIn } from './core/session';

export const routes: Routes = [
  // The screen of a shop: loads nothing of the back office and needs no token.
  { path: 'd/:id', title: 'Shelfcast', loadComponent: () => import('./screen/screen').then((m) => m.Screen) },
  {
    path: 'sign-in',
    title: 'Shelfcast',
    loadComponent: () => import('./shell/sign-in').then((m) => m.SignIn),
  },
  {
    path: '',
    canActivate: [signedIn],
    loadComponent: () => import('./shell/shell').then((m) => m.Shell),
    children: [
      { path: '', pathMatch: 'full', redirectTo: 'products' },
      { path: 'products', loadComponent: () => import('./products/products').then((m) => m.Products) },
      { path: 'print', loadComponent: () => import('./print/print').then((m) => m.Print) },
      { path: 'displays', loadComponent: () => import('./displays/displays').then((m) => m.Displays) },
      { path: 'imports', loadComponent: () => import('./imports/imports').then((m) => m.Imports) },
      { path: 'stores', loadComponent: () => import('./stores/stores').then((m) => m.Stores) },
    ],
  },
  { path: '**', redirectTo: '' },
];
