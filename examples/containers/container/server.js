// Stands in for an agent: a server that the worker reaches with fetch().
const { createServer } = require("node:http");
const { readdirSync } = require("node:fs");
createServer((_, res) => {
  res.setHeader("content-type", "application/json");
  res.end(JSON.stringify({ system: `${process.platform} ${process.arch}`, files: readdirSync("/work") }));
}).listen(8080);
