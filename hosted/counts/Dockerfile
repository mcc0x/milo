FROM oven/bun:1.4.5-debian@sha256:3dddea58e1f8f2240eca906b023fedb944f9a8352515a35309fd0c879fe00aaa

WORKDIR /app
COPY server.ts db.ts page.ts schema.sql ./
COPY assets ./assets

ENV NODE_ENV=production \
    DO_NOT_TRACK=1 \
    MILO_COUNTS_HOST=0.0.0.0

USER bun
# For a host that runs the image's own check: ready means the database answers.
HEALTHCHECK --interval=30s --timeout=5s --start-period=90s --retries=3 \
    CMD ["bun", "--no-env-file", "-e", "const r = await fetch(`http://127.0.0.1:${process.env.PORT ?? 6130}/readyz`, { redirect: 'manual', signal: AbortSignal.timeout(4000) }); process.exit(r.status === 200 ? 0 : 1)"]
CMD ["bun", "run", "--no-env-file", "server.ts"]
