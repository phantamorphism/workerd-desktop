FROM node:22-alpine
ENV NODE_EXTRA_CA_CERTS=/etc/cloudflare/certs/cloudflare-containers-ca.crt
COPY server.js /server.js
CMD ["node", "/server.js"]
