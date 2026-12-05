import type { MetadataRoute } from 'next';

export const dynamic = 'force-static';

// The day a page's content last changed, not the day of the build: a date that
// moves on every deploy teaches crawlers to ignore it. Update it with the page.
const modified: Record<string, string> = {
  '/': '2026-12-05',
  '/install/': '2026-12-05',
};

export default function sitemap(): MetadataRoute.Sitemap {
  return ['/', '/install/', '/terms/', '/privacy/'].map(path => ({ url: `https://usemilo.net${path}`, ...(modified[path] && { lastModified: modified[path] }) }));
}
