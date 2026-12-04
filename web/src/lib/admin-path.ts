export function adminPath(route: string): string {
  const base =
    typeof document === 'undefined'
      ? null
      : document.querySelector('base[data-starmin-admin]')?.getAttribute('href')
  return (base ? base.slice(0, -1) : '') + route
}
