CREATE TABLE receipt (id INTEGER PRIMARY KEY, event TEXT NOT NULL UNIQUE, title TEXT NOT NULL);
CREATE TABLE ticket (
    id INTEGER PRIMARY KEY REFERENCES receipt(id), title TEXT NOT NULL,
    state TEXT NOT NULL, tag TEXT NOT NULL, next TEXT NOT NULL
);
CREATE TABLE intent (id INTEGER PRIMARY KEY REFERENCES ticket(id), action TEXT NOT NULL);
WITH RECURSIVE seed(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seed WHERE i<256)
INSERT INTO receipt SELECT i,'seed-'||i,'核对订单取消时限 '||i FROM seed;
INSERT INTO ticket SELECT id,title,'working','订单','核对已确认的例外' FROM receipt;
INSERT INTO intent SELECT id,'route' FROM ticket;
