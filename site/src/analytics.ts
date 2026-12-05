// Visitor analytics for the public website, and the only place they are set.
// The privacy page says what is recorded; keep the two in step.
//
// A fork: empty `script` or `websiteId` and no page carries the tracker, or
// point all three at an Umami of your own. As they stand, a copy served from
// any other hostname reports nothing.
export const analytics = {
  // The tracker of an Umami instance. Page views go to /api/send beside it.
  script: 'https://stats.usemilo.net/script.js',
  websiteId: '3dbc6100-a73a-492d-88c3-1eeadf0d7588',
  // The tracker reports only from these hostnames, compared whole and
  // separated by commas, so not from a local build, a preview or a fork.
  domains: 'usemilo.net',
};
