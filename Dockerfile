FROM node:22-alpine
WORKDIR /app
COPY mcp-server/package.json ./
COPY mcp-server/bin ./bin
RUN chmod +x ./bin/chronovm-mcp.mjs
ENTRYPOINT ["node", "/app/bin/chronovm-mcp.mjs"]
