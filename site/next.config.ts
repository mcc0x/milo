import type { NextConfig } from 'next';
import { PHASE_PRODUCTION_BUILD } from 'next/constants';

// A static export: site/container/Dockerfile copies dist/ into the nginx image.
export default (phase: string): NextConfig => ({
  output: 'export',
  trailingSlash: true,
  devIndicators: false,
  // Only a build writes to dist/. `next dev` keeps its own files in .next/.
  ...(phase === PHASE_PRODUCTION_BUILD && { distDir: 'dist' }),
});
