# Test-only, offline context. The host verifies this exact cached amd64 base before building.
FROM debian@sha256:f9c6a2fd2ddbc23e336b6257a5245e31f996953ef06cd13a59fa0a1df2d5c252

# Positive controls use these same-UID targets only when the host explicitly lifts root read-only.
RUN mkdir -p /probe/root-control \
    && printf 'd9-root-control:modify\n' > /probe/root-control/modify.txt \
    && printf 'd9-root-control:rename\n' > /probe/root-control/rename.txt \
    && printf 'd9-root-control:delete\n' > /probe/root-control/delete.txt \
    && chown -R 65532:65532 /probe/root-control \
    && chmod 0755 /probe /probe/root-control \
    && chmod 0644 /probe/root-control/*.txt

COPY --chmod=0555 probe.sh /probe/probe.sh
ENV PATH=/usr/bin:/bin HOME=/nonexistent LANG=C LC_ALL=C
WORKDIR /probe
USER 65532:65532

# This bounds trusted finite fixtures; it is not an adversary-resistant execution watchdog.
ENTRYPOINT ["/usr/bin/timeout", "--signal=TERM", "--kill-after=2s", "28s", "/bin/bash", "--noprofile", "--norc", "/probe/probe.sh"]
CMD ["filesystem"]
