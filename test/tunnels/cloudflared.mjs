#!/usr/bin/env node
// A stand-in for `cloudflared tunnel --config <file> run`. No account, no network.
import { readFileSync } from "node:fs";
import { listen, mode } from "./lib.mjs";

const [tunnel, flag, file, run] = process.argv.slice(2);
if (tunnel !== "tunnel" || flag !== "--config" || run !== "run") process.exit(2);
const config = JSON.parse(readFileSync(file, "utf8"));
const at = (host) => config.ingress.find((r) => !r.hostname || r.hostname === host)?.service;
listen("cloudflared", (req) => {
  const to = at(req.headers.host.split(":")[0]);
  return to.startsWith("http://") && { port: new URL(to).port, headers: { "cf-connecting-ip": "203.0.113.8", "cf-ray": "1", "x-forwarded-for": "203.0.113.8", "x-forwarded-proto": mode() === "plain" ? "http" : "https" } };
}, { config }, `2027-01-01T00:00:00Z INF Registered tunnel connection connIndex=0${mode() === "remote" ? '\n2027-01-01T00:00:00Z INF Updated to new configuration config="{}" version=0' : ""}`);
