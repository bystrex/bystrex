# Bystrex in a distroless container: the image holds only the static binary —
# no shell, no package manager, no interpreter. The process runs
# as the nonroot user (uid 65532) and writes only to the site folder /site.
#
#   docker build -f deploy/Dockerfile -t bystrex .
#   docker run -d --name site --read-only --cap-drop ALL \
#     --security-opt no-new-privileges --tmpfs /tmp \
#     -p 127.0.0.1:8080:8080 -v /srv/site:/site bystrex

FROM rust:1.94-alpine AS build
RUN apk add --no-cache musl-dev gcc g++ make
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p bystrex-cli \
 && strip target/release/bystrex

FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /src/target/release/bystrex /usr/local/bin/bystrex
WORKDIR /site
USER nonroot
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/bystrex"]
CMD ["serve", "--dir", "/site", "--bind", "0.0.0.0:8080"]
