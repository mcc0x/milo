import { analytics } from '../analytics';

// A plain deferred tag, so it is in every page's first HTML and never holds up
// rendering. The tracker follows later navigation inside the site by itself.
export function Analytics({ config = analytics }: { config?: typeof analytics }) {
  const { script, websiteId, domains } = config;
  if (!script || !websiteId) return null;
  return <script defer src={script} data-website-id={websiteId} data-domains={domains || undefined} data-do-not-track="true" />;
}
