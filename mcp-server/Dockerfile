FROM node:22-alpine

WORKDIR /app

COPY bin ./bin
COPY package.json ./

RUN chmod +x ./bin/chronovm-mcp.mjs

CMD ["node", "/app/bin/chronovm-mcp.mjs"]