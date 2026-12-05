# The public website as a container: a static export served by nginx.
# Build with site/ as the context, from the repository root:
#
#   docker build -f site/container/Dockerfile -t milo-site site
#
# It lives in this folder because a Dockerfile directly in site/ would be
# picked up by a builder that looks for one in the service's root directory.
# Nothing outside site/ is read: the install page uses the committed
# src/generated/install.md.

FROM oven/bun:1.4.5-debian@sha256:3dddea58e1f8f2240eca906b023fedb944f9a8352515a35309fd0c879fe00aaa AS bun

FROM node:26-bookworm-slim@sha256:c54438ba7af5c051f986abcbd084d07111a0c442343f3c27941806a4dddcb57c AS build
COPY --from=bun /usr/local/bin/bun /usr/local/bin/bun
WORKDIR /site
ENV NEXT_TELEMETRY_DISABLED=1 \
    DO_NOT_TRACK=1
COPY package.json bun.lock ./
RUN bun install --frozen-lockfile
COPY next.config.ts tsconfig.json ./
COPY public ./public
COPY src ./src
RUN bun run build

FROM nginx:1.30-alpine@sha256:8eb04fe3b385090e9aa02961f77398ad09b6bf33ab07f6669a5bb7acce22c0d3
COPY container/nginx.conf /etc/nginx/nginx.conf
COPY --from=build /site/dist /srv/site
# The check runs as root and leaves a pid file that the unprivileged user
# below could not replace, so nginx would refuse to start.
RUN nginx -t -q && rm -f /tmp/nginx.pid

# The image's own user, by number so that a runtime can check it is not root.
USER 101:101
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["wget", "-q", "-O", "/dev/null", "http://127.0.0.1:8080/healthz"]
# Started directly: the base image's entrypoint scripts edit a default
# configuration this image does not use.
ENTRYPOINT ["nginx", "-g", "daemon off;"]
