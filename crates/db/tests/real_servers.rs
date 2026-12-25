//! Values of the types a server has beyond the common scalars, read and
//! written on real servers: PostgreSQL at `TERMIDE_TEST_PG_URL`, MySQL at
//! `TERMIDE_TEST_MYSQL_URL` (a MariaDB server will do as well), MariaDB at
//! `TERMIDE_TEST_MARIADB_URL`, each naming a scratch database. Run with
//! `cargo test -p termide-db --test real_servers -- --ignored`.

#![allow(clippy::unwrap_used, reason = "tests")]

use termide_db::{Condition, DbConnection, DbValue, FilterOp, PageRequest, SortDir};

fn text(s: &str) -> DbValue {
    DbValue::Text(s.to_string())
}

fn page(db: &DbConnection, order: &str, filters: Vec<Condition>) -> Vec<Vec<DbValue>> {
    db.page(PageRequest {
        table: "zoo".into(),
        limit: 10,
        offset: 0,
        order_by: vec![(order.into(), SortDir::Asc)],
        filters,
    })
    .recv()
    .unwrap()
    .unwrap()
    .rows
}

fn update(db: &DbConnection, key: DbValue, column: &str, value: DbValue) {
    let key = vec![("id".to_string(), key)];
    let done = db.update_cell("zoo", key, column, value).recv().unwrap();
    assert!(done.is_ok(), "{column}: {done:?}");
}

#[test]
#[ignore = "needs a PostgreSQL server"]
fn postgres_values_of_every_type() {
    let url = std::env::var("TERMIDE_TEST_PG_URL").unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        sqlx::raw_sql(
            "DROP TABLE IF EXISTS zoo; DROP TYPE IF EXISTS mood; DROP DOMAIN IF EXISTS small;
             CREATE TYPE mood AS ENUM ('sad', 'ok'); CREATE DOMAIN small AS int;
             CREATE TABLE zoo (id uuid PRIMARY KEY, n numeric, at timestamp, j jsonb,
                 a int[], m mood, d small, ip inet, i int, nothing uuid);
             INSERT INTO zoo VALUES
              ('00000000-0000-0000-0000-000000000001', 10.50, '2024-01-02 03:04:05',
               '{\"a\": 1}', '{1,2}', 'ok', 7, '10.0.0.1', 3, NULL),
              ('00000000-0000-0000-0000-000000000002', 9, NULL, NULL, NULL, NULL, NULL,
               NULL, NULL, NULL);",
        )
        .execute(&pool)
        .await
        .unwrap();
    });
    let db = DbConnection::connect(&url).unwrap();
    let id = text("00000000-0000-0000-0000-000000000001");
    let rows = page(&db, "n", vec![]);
    assert_eq!(rows[0][1], text("9"), "sorted as numbers");
    assert_eq!(
        rows[1],
        [
            id.clone(),
            text("10.50"),
            text("2024-01-02 03:04:05"),
            text("{\"a\": 1}"),
            text("{1,2}"),
            text("ok"),
            DbValue::Int(7),
            text("10.0.0.1/32"),
            DbValue::Int(3),
            DbValue::Null,
        ]
    );
    let long = "12345678901234567890.123456789";
    for (column, value) in [("n", long), ("a", "{3}"), ("m", "sad"), ("j", "[1]")] {
        update(&db, id.clone(), column, text(value));
    }
    let filter = Condition {
        column: "id".into(),
        op: FilterOp::Eq,
        value: Some(id),
    };
    let rows = page(&db, "id", vec![filter]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][1], text(long));
    assert_eq!(rows[0][3..6], [text("[1]"), text("{3}"), text("sad")]);
}

#[test]
#[ignore = "needs a MySQL server"]
fn mysql_values_of_every_type() {
    let url = std::env::var("TERMIDE_TEST_MYSQL_URL").unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let pool = sqlx::MySqlPool::connect(&url).await.unwrap();
        sqlx::raw_sql(
            "DROP TABLE IF EXISTS zoo;
             CREATE TABLE zoo (id bigint unsigned PRIMARY KEY, n decimal(30,9), at datetime,
                 j json, m enum('sad','ok'), b bit(8), y year, p point, t time,
                 small tinyint unsigned, flag tinyint(1), nothing bigint unsigned);
             INSERT INTO zoo VALUES
              (5, 10.5, '2024-01-02 03:04:05', '{\"a\": 1}', 'ok', b'101', 2024,
               POINT(1, 2), '03:04:05', 200, 1, NULL),
              (18446744073709551615, 9, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
               NULL);",
        )
        .execute(&pool)
        .await
        .unwrap();
    });
    let db = DbConnection::connect(&url).unwrap();
    let rows = page(&db, "n", vec![]);
    let max = text("18446744073709551615");
    assert_eq!(rows[0][0], max, "sorted as numbers");
    assert_eq!(
        rows[1],
        [
            DbValue::Int(5),
            text("10.500000000"),
            text("2024-01-02 03:04:05"),
            text("{\"a\": 1}"),
            text("ok"),
            DbValue::Int(5),
            text("2024"),
            text("POINT(1 2)"),
            text("03:04:05"),
            DbValue::Int(200),
            DbValue::Int(1),
            DbValue::Null,
        ]
    );
    let long = "123456789012345678901.123456789";
    update(&db, max, "n", text(long));
    update(&db, DbValue::Int(5), "m", text("sad"));
    let rows = page(&db, "id", vec![]);
    assert_eq!(rows[0][4], text("sad"));
    assert_eq!(rows[1][1], text(long));
}

/// MariaDB speaks MySQL's protocol but has types of its own, and keeps JSON
/// as text.
#[test]
#[ignore = "needs a MariaDB server"]
fn mariadb_values_of_its_own_types() {
    let url = std::env::var("TERMIDE_TEST_MARIADB_URL").unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let pool = sqlx::MySqlPool::connect(&url).await.unwrap();
        sqlx::raw_sql(
            "DROP TABLE IF EXISTS zoo;
             CREATE TABLE zoo (id uuid PRIMARY KEY, ip4 inet4, ip6 inet6, j json,
                 s set('a','b'), raw varbinary(8), at timestamp(3) NULL, d double, nothing uuid);
             INSERT INTO zoo VALUES
              ('00000000-0000-0000-0000-000000000001', '10.0.0.1', '::1', '{\"a\": 1}',
               'a,b', x'00ff', '2024-01-02 03:04:05.250', 1.5, NULL);",
        )
        .execute(&pool)
        .await
        .unwrap();
    });
    let db = DbConnection::connect(&url).unwrap();
    let id = text("00000000-0000-0000-0000-000000000001");
    let rows = page(&db, "id", vec![]);
    assert_eq!(
        rows[0],
        [
            id.clone(),
            text("10.0.0.1"),
            text("::1"),
            text("{\"a\": 1}"),
            text("a,b"),
            DbValue::Bytes(vec![0, 255]),
            text("2024-01-02 03:04:05.250"),
            DbValue::Float(1.5),
            DbValue::Null,
        ]
    );
    update(&db, id.clone(), "ip6", text("fe80::2"));
    update(&db, id.clone(), "j", text("[1]"));
    let filter = Condition {
        column: "id".into(),
        op: FilterOp::Eq,
        value: Some(id),
    };
    let rows = page(&db, "id", vec![filter]);
    assert_eq!(rows[0][2..4], [text("fe80::2"), text("[1]")]);
}
