# strila-node: Zoom (Linux) + strila-node + агент у одному контейнері без графічного екрана.
# Збирається в CI: docker build -f node/Dockerfile .
FROM rust:1-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends libasound2-dev pkg-config && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY assets ./assets
COPY catalog ./catalog
RUN cargo build --release --no-default-features --bin strila-node

FROM ubuntu:24.04
# ZOOM_DEB=none збирає образ без Zoom (лише для перевірки звуку, екрана й агента)
ARG ZOOM_DEB=https://zoom.us/client/latest/zoom_amd64.deb
ENV DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8 TZ=Europe/Kyiv DISPLAY=:99
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates curl tini xvfb openbox x11vnc pulseaudio pulseaudio-utils \
      python3 python3-websockets dbus-x11 procps fonts-dejavu fonts-noto-core libasound2t64 libssl3t64 \
    && if [ "$ZOOM_DEB" != "none" ]; then curl -fsSL -o /tmp/zoom.deb "$ZOOM_DEB" \
         && apt-get install -y --no-install-recommends /tmp/zoom.deb && rm -f /tmp/zoom.deb; fi \
    && rm -rf /var/lib/apt/lists/*
# в ubuntu:24.04 uid 1000 зайнятий користувачем ubuntu
RUN userdel -r ubuntu 2>/dev/null || true; useradd -m -u 1000 -s /bin/bash strila
COPY --from=build /src/target/release/strila-node /opt/strila/strila-node
COPY node/agent.py node/start-node.sh /opt/strila/
RUN chmod 755 /opt/strila/*
USER strila
WORKDIR /home/strila
VOLUME /home/strila
ENTRYPOINT ["/usr/bin/tini", "--", "/opt/strila/start-node.sh"]
