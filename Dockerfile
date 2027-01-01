# Cell with no window, for a container: its manager opens in a browser. See "In a container" in the README.
FROM node:22-bookworm-slim AS packages
WORKDIR /opt/cell
COPY package.json package-lock.json .npmrc ./
COPY packages/sdk packages/sdk
RUN npm ci --omit=dev --no-audit --no-fund

FROM rust:1.92-slim-bookworm AS build
WORKDIR /cell
COPY . .
# The library that the pages are made with. The program holds them.
COPY --from=packages /opt/cell/node_modules/@phantamorphism/palette node_modules/@phantamorphism/palette
RUN cargo build --release --locked -p cell-core

FROM node:22-bookworm-slim
# For apps from Git.
RUN apt-get update && apt-get install -y --no-install-recommends git openssh-client && rm -rf /var/lib/apt/lists/*
# For those, and for apps that call other sites.
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
WORKDIR /opt/cell
COPY --from=packages /opt/cell .
COPY --from=build /cell/target/release/cell-core bin/
COPY examples /examples
# The same command as elsewhere. It finds the core where npm would have put it.
RUN system="$(node -p '`${process.platform}-${process.arch}`')" \
  && mkdir -p "node_modules/@phantamorphism/cell-$system" \
  && ln -s /opt/cell/bin "node_modules/@phantamorphism/cell-$system/bin" \
  && echo '{}' > "node_modules/@phantamorphism/cell-$system/package.json" \
  && ln -s /opt/cell/packages/sdk/cli.mjs /usr/local/bin/cell \
  && mkdir /data && chown node /data
ENV CELL_DATA=/data CELL_LISTEN=0.0.0.0 CELL_PORT=4400 CELL_SECRETS=file
USER node
WORKDIR /home/node
VOLUME /data
EXPOSE 4400
ENTRYPOINT ["cell", "--headless"]
