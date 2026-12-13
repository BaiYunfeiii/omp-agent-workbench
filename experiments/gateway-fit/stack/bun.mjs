// Matches the single-client SQL boundary in src/main.rs. Synthetic data only.
import { Database } from "bun:sqlite";
import { Hono } from "hono";
import { readFileSync } from "node:fs";

const db = new Database(Bun.argv[2]);
db.exec(readFileSync(new URL("./config.sql", import.meta.url), "utf8"));
const [wal,sync,version] = db.query(
  "SELECT journal_mode,synchronous,sqlite_version() FROM pragma_journal_mode,pragma_synchronous"
).values()[0];

const receive = db.transaction(({event,title})=>{
  const {changes} = db.query("INSERT OR IGNORE INTO receipt(event,title) VALUES (?,?)").run(event,title);
  const row = db.query("SELECT id,title FROM receipt WHERE event=?").get(event);
  if (changes) {
    db.query("INSERT INTO ticket VALUES (?,?,'queued','订单','等待分派')").run(row.id,row.title);
    db.query("INSERT INTO intent VALUES (?,'route')").run(row.id);
  }
  return {id:row.id, status: changes?202:(title===row.title?200:409)};
});
const app = new Hono();
app.get("/board",c=>c.json(
  db.query("SELECT id,title,state,tag,next FROM ticket ORDER BY id DESC LIMIT 40").all()
));
app.post("/inbox",async c=>{
  const {id,status}=receive.immediate(await c.req.json());
  return c.json({id},status);
});
const server=Bun.serve({hostname:"127.0.0.1",port:0,fetch:app.fetch});
console.log("READY", server.port, wal, sync, version);
