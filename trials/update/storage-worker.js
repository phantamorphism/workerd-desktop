import { DurableObject } from "cloudflare:workers";
export class Box extends DurableObject {
  constructor(c,e){super(c,e);c.storage.sql.exec("CREATE TABLE IF NOT EXISTS t (id INTEGER PRIMARY KEY, v TEXT)");
    c.storage.sql.exec("CREATE VIRTUAL TABLE IF NOT EXISTS f USING fts5(v)");}
  async put(v){const s=this.ctx.storage;s.sql.exec("INSERT INTO t (v) VALUES (?)",v);s.sql.exec("INSERT INTO f VALUES (?)",v);await s.put("k:"+v,{v,at:new Date(0),big:12n,m:new Map([[1,new Set([v])]])});await s.setAlarm(Date.now()+864e5);return this.get();}
  alarm(){}
  async get(){const s=this.ctx.storage;return {t:s.sql.exec("SELECT v FROM t ORDER BY id").toArray().map(r=>r.v),f:s.sql.exec("SELECT count(*) n FROM f").one().n,k:[...(await s.list({prefix:"k:"})).values()].map(x=>x.v+x.big+x.m.size+x.at.getTime()),alarm:!!(await s.getAlarm())};}
}
export default {async fetch(r,e){const u=new URL(r.url),b=e.BOX.get(e.BOX.idFromName("a"));return Response.json(u.pathname==="/put"?await b.put(u.searchParams.get("v")):await b.get());}};
