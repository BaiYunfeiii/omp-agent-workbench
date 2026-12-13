// Local, single-client comparison only. No OMP, background worker or external calls.
use axum::{extract::State, http::StatusCode, routing::{get, post}, Json, Router};
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{io::Write, sync::{Arc, Mutex}};

type Db = Arc<Mutex<Connection>>;
#[derive(Deserialize)]
struct Request {
    event: String,
    title: String,
}
#[derive(Serialize)]
struct Card {
    id: i64,
    title: String,
    state: String,
    tag: String,
    next: String,
}
#[derive(Serialize)]
struct Receipt {
    id: i64,
}

async fn inbox(State(db): State<Db>, Json(input): Json<Request>) -> (StatusCode, Json<Receipt>) {
    let mut conn = db.lock().unwrap();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
    let changed = tx.prepare_cached("INSERT OR IGNORE INTO receipt(event,title) VALUES (?,?)")
        .unwrap().execute(params![input.event,input.title]).unwrap();
    let (id, title): (i64, String) = tx.prepare_cached("SELECT id,title FROM receipt WHERE event=?")
        .unwrap().query_row([&input.event], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    let status = if changed != 0 {
        tx.prepare_cached("INSERT INTO ticket VALUES (?,?,'queued','订单','等待分派')")
            .unwrap().execute(params![id,title]).unwrap();
        tx.prepare_cached("INSERT INTO intent VALUES (?,'route')")
            .unwrap().execute([id]).unwrap();
        StatusCode::ACCEPTED
    } else if title != input.title {
        StatusCode::CONFLICT
    } else {
        StatusCode::OK
    };
    tx.commit().unwrap();
    (status, Json(Receipt { id }))
}

async fn board(State(db): State<Db>) -> Json<Vec<Card>> {
    let conn = db.lock().unwrap();
    let mut query = conn.prepare_cached("SELECT id,title,state,tag,next FROM ticket ORDER BY id DESC LIMIT 40").unwrap();
    let cards = query.query_map([], |row| Ok(Card {
        id:row.get(0)?, title:row.get(1)?, state:row.get(2)?, tag:row.get(3)?, next:row.get(4)?
    })).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
    Json(cards)
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let path = std::env::args_os().nth(1).expect("provide a disposable initialized database");
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("../config.sql")).unwrap();
    let (wal,sync,version):(String,i64,String) = db.query_row(
        "SELECT journal_mode,synchronous,sqlite_version() FROM pragma_journal_mode,pragma_synchronous",[],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
    let app = Router::new().route("/board",get(board)).route("/inbox",post(inbox))
        .with_state(Arc::new(Mutex::new(db)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("READY {} {} {} {}",listener.local_addr().unwrap().port(),wal,sync,version);
    std::io::stdout().flush().unwrap();
    axum::serve(listener,app).await.unwrap();
}
