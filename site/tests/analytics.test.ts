import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { analytics } from '../src/analytics.ts';
import { Analytics } from '../src/app/analytics.tsx';

const render = (props?: Partial<typeof analytics>) =>
  renderToStaticMarkup(createElement(Analytics, { config: { ...analytics, ...props } }));

test('the tracker is deferred, kept to its hostnames and honours Do Not Track', () => {
  assert.equal(
    render({ script: 'https://stats.example/script.js', websiteId: 'an-id', domains: 'example.org' }),
    '<script defer="" src="https://stats.example/script.js" data-website-id="an-id" data-domains="example.org" data-do-not-track="true"></script>',
  );
});

test('no tracker is written when its address or website is unset', () => {
  assert.equal(render({ script: '' }), '');
  assert.equal(render({ websiteId: '' }), '');
});

test('the published site reports only from its own hostname', () => {
  assert.equal(analytics.domains, 'usemilo.net');
  assert.match(render(), / data-domains="usemilo\.net" /);
});
