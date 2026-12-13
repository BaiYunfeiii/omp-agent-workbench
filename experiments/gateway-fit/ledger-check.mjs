// Executable counterexamples for D30. Synthetic inputs and an independent effect ledger.
// The one-slot limit and ticket/role key exercise a sequential case only.
// D34 requires distinct action identities for parallel work, even in the same role.
// A DB reconnect stands in for restarting the coordinator. No OMP process, Git or HTTP calls.
import { Database } from 'bun:sqlite';
import { strict as assert } from 'node:assert';
import { mkdtempSync, rmSync } from 'node:fs';
import { join, dirname, resolve, basename } from 'node:path';
import { tmpdir } from 'node:os';

const root=resolve(tmpdir()), dir=mkdtempSync(join(root,'omp-ledger-proof-'));
function connect(name){
  const db=new Database(join(dir,name+'.db'),{create:true});
  db.exec('PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON');
  return db;
}
let db=connect('control');
const outside=connect('target');
const changes=(sql,...args)=>db.query(sql).run(...args).changes;
const row=(sql,...args)=>db.query(sql).get(...args);
const tx=fn=>db.transaction(fn).immediate();
const count=()=>row("SELECT count(*) n FROM run WHERE phase IN ('claimed','live','unknown')").n;
let peak=0;
function receive(source,event,text,interrupt=false){
  return tx(()=>{
    const existing=row('SELECT * FROM receipt WHERE source=? AND event=?',source,event);
    if(existing)return existing.text===text ? existing.ticket : 'conflict';
    const id=crypto.randomUUID();
    changes('INSERT INTO ticket VALUES (?,1,0)',id);
    changes('INSERT INTO receipt VALUES (?,?,?,?)',source,event,text,id);
    if(interrupt)throw Error('before durable enqueue');
    changes("INSERT INTO run VALUES (?,?,'route',1,'queued',NULL)",id+'/route',id);
    return id;
  });
}
function claim(id){
  return tx(()=>{
    if(count()>=1)return null;
    const token=crypto.randomUUID();
    const n=changes(`UPDATE run SET phase='claimed',token=?
      WHERE id=? AND phase='queued' AND EXISTS(
        SELECT 1 FROM ticket WHERE ticket.id=run.ticket AND rev=run.basis AND held=0)`,token,id);
    peak=Math.max(peak,count());
    return n===1?token:null;
  });
}
function begin(id,token){
  return changes(`UPDATE run SET phase='live' WHERE id=? AND token=? AND phase='claimed'
    AND EXISTS(SELECT 1 FROM ticket WHERE ticket.id=run.ticket AND rev=run.basis AND held=0)`,id,token);
}
function next(id,token,role){
  return tx(()=>{
    const r=row(`SELECT r.ticket,r.basis FROM run r JOIN ticket t ON t.id=r.ticket
      WHERE r.id=? AND r.token=? AND r.phase='live' AND t.rev=r.basis AND t.held=0`,id,token);
    if(!r)return false;
    changes("INSERT OR IGNORE INTO run VALUES (?,?,?,?,'queued',NULL)",r.ticket+'/'+role,r.ticket,role,r.basis);
    return true;
  });
}
function stop(ticket){
  tx(()=>{
    assert.equal(changes('UPDATE ticket SET held=1,rev=rev+1 WHERE id=? AND held=0',ticket),1);
    changes("UPDATE run SET phase='cancelled' WHERE ticket=? AND phase='queued'",ticket);
  });
}
// Caller must already have established exit. In this fixture that fact is supplied explicitly.
function exited(id,token){
  return changes("UPDATE run SET phase='exited' WHERE id=? AND token=? AND phase IN ('claimed','live','unknown')",id,token);
}
try {
  db.exec(`
    CREATE TABLE ticket(id TEXT PRIMARY KEY,rev INTEGER NOT NULL,held INTEGER NOT NULL);
    CREATE TABLE receipt(source TEXT,event TEXT,text TEXT,ticket TEXT REFERENCES ticket,PRIMARY KEY(source,event));
    CREATE TABLE run(id TEXT PRIMARY KEY,ticket TEXT REFERENCES ticket,role TEXT,basis INTEGER,phase TEXT,token TEXT);
    CREATE TABLE effect(id TEXT PRIMARY KEY,run TEXT REFERENCES run,phase TEXT);
  `);
  // No unique constraint here: a second external action would be observable.
  outside.exec('CREATE TABLE actual(id TEXT)');
  assert.throws(()=>receive('s','broken','example',true),/durable enqueue/);
  assert.equal(row('SELECT count(*) n FROM receipt').n+row('SELECT count(*) n FROM ticket').n,0);
  // Hold the exact run, phase and token constant. Only the ticket revision changes.
  const current=receive('s','revision','old requirement'), id=current+'/route';
  const original=claim(id);assert.ok(original);assert.equal(begin(id,original),1);
  changes('UPDATE ticket SET rev=rev+1 WHERE id=?',current);
  assert.equal(next(id,original,'obsolete'),false);
  assert.equal(row('SELECT count(*) n FROM run WHERE ticket=?',current).n,1);
  assert.equal(exited(id,original),1);
  // Simulate reassignment after confirmed exit, then replay the previously valid token.
  changes("UPDATE run SET phase='queued',basis=2,token=NULL WHERE id=?",id);
  const replacement=claim(id);assert.ok(replacement && replacement!==original);
  assert.equal(begin(id,replacement),1);
  assert.equal(exited(id,original),0);
  assert.equal(next(id,original,'obsolete'),false);
  assert.equal(next(id,replacement,'current'),true);
  stop(current);
  assert.equal(exited(id,replacement),1);
  console.log('PASS changed revision with live run; previous token rejected after reassignment');
  for(let i=0;i<20;i++){
    const event='E'+i, t=receive('s',event,'deploy-check'), route=t+'/route', work=t+'/work';
    assert.equal(receive('s',event,'deploy-check'),t);
    assert.equal(receive('s',event,'different'),'conflict');
    const r=claim(route);assert.ok(r);assert.equal(begin(route,r),1);
    assert.ok(next(route,r,'work'));assert.ok(next(route,r,'work'));
    assert.equal(claim(work),null);
    assert.equal(exited(route,'wrong'),0);
    assert.equal(exited(route,r),1);
    const w=claim(work);assert.ok(w);assert.equal(begin(work,w),1);
    changes("INSERT INTO effect VALUES (?,?,'unknown')",event,work);
    outside.query('INSERT INTO actual VALUES (?)').run(event);
    // The write succeeded, its acknowledgement did not reach the coordinator.
    db.close();db=connect('control');
    changes("UPDATE run SET phase='unknown' WHERE phase IN ('claimed','live')");
    const b=receive('s','other'+i,'independent');
    assert.equal(receive('s',event,'deploy-check'),t);
    assert.equal(claim(b+'/route'),null);
    stop(t);
    assert.equal(next(work,w,'verify'),false);
    assert.equal(row("SELECT count(*) n FROM run WHERE ticket=? AND role='verify'",t).n,0);
    assert.equal(exited(work,'wrong'),0);
    assert.equal(claim(b+'/route'),null);
    assert.equal(row('SELECT phase FROM effect WHERE id=?',event).phase,'unknown');
    assert.equal(outside.query('SELECT count(*) n FROM actual WHERE id=?').get(event).n,1);
    changes("UPDATE effect SET phase='observed' WHERE id=?",event);
    assert.equal(exited(work,w),1);
    const other=claim(b+'/route');assert.ok(other);
    stop(b); // A stop that lands between reservation and launch must invalidate the launch.
    assert.equal(begin(b+'/route',other),0);
    assert.equal(exited(b+'/route',other),1);
    assert.equal(count(),0);
  }
  assert.equal(peak,1);
  assert.equal(outside.query('SELECT count(*) n FROM actual').get().n,20);
  console.log('PASS rollback, idempotency/conflict, cap=1, stale token, stop before launch');
  console.log('PASS 20 sequential reconnects, 20 target writes, peak held slots=1, stale downstream jobs=0');
} finally {
  db.close();outside.close();
  assert.ok(dirname(dir)===root && basename(dir).startsWith('omp-ledger-proof-'));
  rmSync(dir,{recursive:true,force:true,maxRetries:10,retryDelay:100});
}
