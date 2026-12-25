//! Engine layer: per-backend sqlx pools and the async query primitives.
//!
//! Reads are `SELECT`/metadata queries; the only write is a single-row
//! `UPDATE` addressed by primary key ([`update_cell`]). Table and column
//! identifiers are quoted (never parameterised — they can't be), while every
//! user-supplied *value* (filter operands, updated values, key values) is
//! bound as a parameter.
//!
//! sqlx 0.9 takes `query()`'s SQL as [`sqlx::SqlSafeStr`]: a literal is
//! accepted as-is, a runtime-built `String` has to be marked with
//! [`sqlx::AssertSqlSafe`]. Every built statement here comes from `format!`
//! over [`quote_ident`]ed identifiers, engine keywords and bind placeholders,
//! so each is marked once at the call rather than re-audited per backend.

use std::str::FromStr;

use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Column, Row, ValueRef};

use crate::{
    ColumnInfo, ColumnValueRow, Condition, DbBackend, DbError, DbValue, FilterOp, Page,
    PageRequest, SortDir, TypeCategory,
};

/// Bind a slice of [`DbValue`]s onto a concrete sqlx query, in order. Works for
/// any engine's query type because all three support these scalar binds.
macro_rules! bind_values {
    ($q:expr, $binds:expr) => {{
        let mut q = $q;
        for v in $binds.iter() {
            q = match v {
                DbValue::Int(i) => q.bind(*i),
                DbValue::Float(f) => q.bind(*f),
                DbValue::Bool(b) => q.bind(*b),
                DbValue::Text(s) => q.bind(s.clone()),
                DbValue::Bytes(b) => q.bind(b.clone()),
                // `update_cell` refuses one; a filter never holds one.
                DbValue::Null | DbValue::Unsupported(_) => q.bind(Option::<String>::None),
            };
        }
        q
    }};
}

/// A live pool, one variant per supported engine.
pub(crate) enum Pool {
    Sqlite(sqlx::SqlitePool),
    Postgres(sqlx::PgPool),
    MySql(sqlx::MySqlPool),
}

/// Connect to `url`, returning a single-connection pool. SQLite opens
/// read-only so browsing can never mutate the file and databases on read-only
/// media still open; the pool is reopened writable on the first edit (see
/// [`connect_writable`]). Postgres/MySQL have no such mode — they simply are
/// not sent writes until the user edits a cell.
pub(crate) async fn connect(url: &str) -> Result<Pool, DbError> {
    connect_with_writes(url, false).await
}

/// Connect with writes enabled — used when an edit is applied, so a viewer
/// that only browses keeps its read-only guarantee.
pub(crate) async fn connect_writable(url: &str) -> Result<Pool, DbError> {
    connect_with_writes(url, true).await
}

/// Refuse a Postgres URL whose query names another server, port or login
/// than its address: the password filled in from the vault is the one kept
/// for the address, and a bookmark from a cloned repository could otherwise
/// show `prod-db` and send that password to `?host=elsewhere`. A socket
/// directory (`host=/run/postgresql`) stays local and is let through.
fn refuse_redirecting_query(url: &str) -> Result<(), DbError> {
    let Some((_, query)) = url.split_once('?') else {
        return Ok(());
    };
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let socket_dir = value.starts_with('/') || value.to_ascii_lowercase().starts_with("%2f");
        let redirects = match key {
            "host" | "hostaddr" => !socket_dir,
            "port" | "user" | "password" => true,
            _ => false,
        };
        if redirects {
            return Err(DbError::Rejected(format!(
                "`{key}=` in the URL's query is not supported: put the server, port and user in the address"
            )));
        }
    }
    Ok(())
}

async fn connect_with_writes(url: &str, writable: bool) -> Result<Pool, DbError> {
    match DbBackend::from_url(url)? {
        DbBackend::Sqlite => {
            let opts = SqliteConnectOptions::from_str(url)?.read_only(!writable);
            let pool = SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(opts)
                .await?;
            Ok(Pool::Sqlite(pool))
        }
        DbBackend::Postgres => {
            refuse_redirecting_query(url)?;
            let mut opts = PgConnectOptions::from_str(url)?;
            // PostgreSQL requires a database to connect to. When the URL omits
            // one, bootstrap on the standard `postgres` maintenance DB so we can
            // still enumerate databases and let the user pick.
            if opts.get_database().is_none_or(str::is_empty) {
                opts = opts.database("postgres");
            }
            let pool = PgPoolOptions::new()
                .max_connections(1)
                .connect_with(opts)
                .await?;
            Ok(Pool::Postgres(pool))
        }
        DbBackend::MySql => {
            let opts = MySqlConnectOptions::from_str(url)?;
            let pool = MySqlPoolOptions::new()
                .max_connections(1)
                .connect_with(opts)
                .await?;
            Ok(Pool::MySql(pool))
        }
    }
}

pub(crate) async fn close(pool: Pool) {
    match pool {
        Pool::Sqlite(p) => p.close().await,
        Pool::Postgres(p) => p.close().await,
        Pool::MySql(p) => p.close().await,
    }
}

/// List user tables (excludes engine internals / system schemas).
pub(crate) async fn list_tables(pool: &Pool) -> Result<Vec<String>, DbError> {
    let sql = match pool {
        Pool::Sqlite(_) => {
            "SELECT name FROM sqlite_master \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name"
        }
        Pool::Postgres(_) => {
            "SELECT table_name::text FROM information_schema.tables \
             WHERE table_schema = current_schema() AND table_type = 'BASE TABLE' \
             ORDER BY table_name"
        }
        Pool::MySql(_) => {
            // Cast to CHAR: MySQL 8 reports `table_name` as VARBINARY, which
            // doesn't decode straight to String.
            "SELECT CAST(table_name AS CHAR) FROM information_schema.tables \
             WHERE table_schema = DATABASE() AND table_type = 'BASE TABLE' \
             ORDER BY table_name"
        }
    };
    match pool {
        Pool::Sqlite(p) => collect_first_column(sqlx::query(sql).fetch_all(p).await?),
        Pool::Postgres(p) => collect_first_column(sqlx::query(sql).fetch_all(p).await?),
        Pool::MySql(p) => collect_first_column(sqlx::query(sql).fetch_all(p).await?),
    }
}

/// List databases/schemas the connection can switch to. SQLite has none.
pub(crate) async fn list_databases(pool: &Pool) -> Result<Vec<String>, DbError> {
    match pool {
        Pool::Sqlite(_) => Ok(Vec::new()),
        Pool::Postgres(p) => {
            // Cast to text: `datname` is the `name` type, which doesn't decode
            // straight to String.
            let sql = "SELECT datname::text FROM pg_catalog.pg_database \
                       WHERE datistemplate = false ORDER BY 1";
            collect_first_column(sqlx::query(sql).fetch_all(p).await?)
        }
        Pool::MySql(p) => {
            // Cast to CHAR: MySQL 8 reports `schema_name` as VARBINARY, which
            // doesn't decode straight to String.
            let sql = "SELECT CAST(schema_name AS CHAR) FROM information_schema.schemata \
                       ORDER BY schema_name";
            collect_first_column(sqlx::query(sql).fetch_all(p).await?)
        }
    }
}

/// Describe a table's columns: name + inferred [`TypeCategory`]. Comes from the
/// engine catalog, so it works for empty tables too (unlike deriving columns
/// from a result set).
pub(crate) async fn columns(pool: &Pool, table: &str) -> Result<Vec<ColumnInfo>, DbError> {
    match pool {
        Pool::Sqlite(p) => {
            let sql = format!(
                "PRAGMA table_info({})",
                quote_ident(DbBackend::Sqlite, table)
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(sql)).fetch_all(p).await?;
            rows.iter()
                .map(|r| {
                    let name: String = r.try_get("name")?;
                    let ty: String = r.try_get("type")?;
                    let notnull: i64 = r.try_get("notnull")?;
                    Ok(ColumnInfo {
                        name,
                        category: sqlite_category(&ty),
                        nullable: notnull == 0,
                    })
                })
                .collect()
        }
        Pool::Postgres(p) => {
            let sql = "SELECT column_name::text AS column_name, data_type::text AS data_type, \
                              is_nullable::text AS is_nullable \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() AND table_name = $1 \
                       ORDER BY ordinal_position";
            let rows = sqlx::query(sql).bind(table).fetch_all(p).await?;
            rows.iter()
                .map(|r| {
                    let name: String = r.try_get("column_name")?;
                    let ty: String = r.try_get("data_type")?;
                    let nullable: String = r.try_get("is_nullable")?;
                    Ok(ColumnInfo {
                        name,
                        category: pg_category(&ty),
                        nullable: nullable.eq_ignore_ascii_case("yes"),
                    })
                })
                .collect()
        }
        Pool::MySql(p) => {
            // Cast to CHAR: MySQL 8 reports some of these as binary strings
            // (`data_type` is LONGBLOB), which don't decode straight to String.
            let sql = "SELECT CAST(column_name AS CHAR) AS column_name, \
                              CAST(data_type AS CHAR) AS data_type, \
                              CAST(is_nullable AS CHAR) AS is_nullable \
                       FROM information_schema.columns \
                       WHERE table_schema = DATABASE() AND table_name = ? \
                       ORDER BY ordinal_position";
            let rows = sqlx::query(sql).bind(table).fetch_all(p).await?;
            rows.iter()
                .map(|r| {
                    let name: String = r.try_get("column_name")?;
                    let ty: String = r.try_get("data_type")?;
                    let nullable: String = r.try_get("is_nullable")?;
                    Ok(ColumnInfo {
                        name,
                        category: mysql_category(&ty),
                        nullable: nullable.eq_ignore_ascii_case("yes"),
                    })
                })
                .collect()
        }
    }
}

/// Primary-key column names for `table`, in key order. Empty when the table
/// has no primary key — cell editing is refused in that case, because without
/// a key there is no way to name exactly one row.
pub(crate) async fn primary_key(pool: &Pool, table: &str) -> Result<Vec<String>, DbError> {
    match pool {
        Pool::Sqlite(p) => {
            let sql = format!(
                "PRAGMA table_info({})",
                quote_ident(DbBackend::Sqlite, table)
            );
            let rows = sqlx::query(sqlx::AssertSqlSafe(sql)).fetch_all(p).await?;
            // `pk` is the 1-based position within the key, 0 for other columns.
            let mut keyed = Vec::new();
            for r in &rows {
                let pk: i64 = r.try_get("pk")?;
                if pk > 0 {
                    keyed.push((pk, r.try_get::<String, _>("name")?));
                }
            }
            keyed.sort_by_key(|(pos, _)| *pos);
            Ok(keyed.into_iter().map(|(_, name)| name).collect())
        }
        Pool::Postgres(p) => {
            // Cast to text: `name`/`sql_identifier` don't decode to String.
            let sql = "SELECT kcu.column_name::text AS column_name \
                       FROM information_schema.table_constraints tc \
                       JOIN information_schema.key_column_usage kcu \
                         ON kcu.constraint_name = tc.constraint_name \
                        AND kcu.table_schema = tc.table_schema \
                       WHERE tc.constraint_type = 'PRIMARY KEY' \
                         AND tc.table_schema = current_schema() \
                         AND tc.table_name = $1 \
                       ORDER BY kcu.ordinal_position";
            collect_first_column(sqlx::query(sql).bind(table).fetch_all(p).await?)
        }
        Pool::MySql(p) => {
            // Cast to CHAR, like the other MySQL catalog queries: MySQL 8 may
            // report information_schema strings as binary.
            let sql = "SELECT CAST(column_name AS CHAR) \
                       FROM information_schema.key_column_usage \
                       WHERE table_schema = DATABASE() AND table_name = ? \
                         AND constraint_name = 'PRIMARY' \
                       ORDER BY ordinal_position";
            collect_first_column(sqlx::query(sql).bind(table).fetch_all(p).await?)
        }
    }
}

/// Column name → its type, as a cast target (`"pg_catalog"."timestamp"`).
///
/// Postgres does not cast a `text` parameter to the column's type on its own
/// (`timestamp > text`, `uuid = text` have no operator, and a `text` value is
/// not assigned to a `date` column), while the panel binds what the user typed
/// as text. Statements on Postgres therefore cast such parameters to the
/// column's type; the other engines convert implicitly and get an empty map.
type ColumnTypes = std::collections::HashMap<String, String>;

/// The types of `table`'s columns on Postgres, quoted for use as a cast
/// target; empty for the other engines. Built from the catalog's schema and
/// type names through [`quote_ident`], so nothing is interpolated unquoted.
/// The base type name drops a modifier like `varchar(20)`, which a comparison
/// does not need and an assignment applies from the column.
async fn column_types(pool: &Pool, table: &str) -> Result<ColumnTypes, DbError> {
    let Pool::Postgres(p) = pool else {
        return Ok(ColumnTypes::new());
    };
    let sql = "SELECT a.attname::text, n.nspname::text, t.typname::text \
               FROM pg_catalog.pg_attribute a \
               JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
               JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
               WHERE a.attrelid = to_regclass($1) AND a.attnum > 0 AND NOT a.attisdropped";
    let rows = sqlx::query(sql)
        .bind(quote_ident(DbBackend::Postgres, table))
        .fetch_all(p)
        .await?;
    rows.iter()
        .map(|r| {
            let column: String = r.try_get(0)?;
            let schema: String = r.try_get(1)?;
            let ty: String = r.try_get(2)?;
            Ok((column, pg_type_ref(&schema, &ty)))
        })
        .collect()
}

/// A Postgres type named by its schema and name, quoted.
fn pg_type_ref(schema: &str, name: &str) -> String {
    format!(
        "{}.{}",
        quote_ident(DbBackend::Postgres, schema),
        quote_ident(DbBackend::Postgres, name)
    )
}

/// The placeholder for bind `idx` holding `value` for column `column`: cast
/// to the column's type when `types` knows it and the value is text or NULL
/// (both bound as `text`), plain otherwise.
fn typed_placeholder(
    backend: DbBackend,
    idx: usize,
    value: &DbValue,
    column: &str,
    types: &ColumnTypes,
) -> String {
    let ph = placeholder(backend, idx);
    match (value, types.get(column)) {
        (DbValue::Text(_) | DbValue::Null, Some(ty)) => format!("{ph}::{ty}"),
        _ => ph,
    }
}

/// Set one column of one row, addressed by its primary key.
///
/// Returns the number of rows the server reports as changed, which the caller
/// checks: anything but 1 means the row the grid displayed is not the row on
/// disk any more (deleted, or the key changed underneath), and the edit is
/// reported as failed rather than silently accepted.
pub(crate) async fn update_cell(
    pool: &Pool,
    table: &str,
    key: &[(String, DbValue)],
    column: &str,
    value: &DbValue,
) -> Result<u64, DbError> {
    if key.is_empty() {
        return Err(DbError::Rejected(
            "table has no primary key, cannot address a row".to_string(),
        ));
    }
    let unsupported = |v: &DbValue| matches!(v, DbValue::Unsupported(_));
    if unsupported(value) || key.iter().any(|(_, v)| unsupported(v)) {
        return Err(DbError::Rejected(
            "a value of a type termide cannot read, cannot write it back".to_string(),
        ));
    }
    let types = column_types(pool, table).await?;
    let (sql, binds) = build_update(backend(pool), table, key, column, value, &types);

    let affected = match pool {
        Pool::Sqlite(p) => bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
            .execute(p)
            .await?
            .rows_affected(),
        Pool::Postgres(p) => bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
            .execute(p)
            .await?
            .rows_affected(),
        Pool::MySql(p) => bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
            .execute(p)
            .await?
            .rows_affected(),
    };
    Ok(affected)
}

/// The `UPDATE` of [`update_cell`] and its binds, in statement order: the
/// new value first, then the key values.
fn build_update(
    backend: DbBackend,
    table: &str,
    key: &[(String, DbValue)],
    column: &str,
    value: &DbValue,
    types: &ColumnTypes,
) -> (String, Vec<DbValue>) {
    let mut binds: Vec<DbValue> = Vec::with_capacity(key.len() + 1);
    binds.push(value.clone());
    let mut conditions = Vec::with_capacity(key.len());
    for (name, key_value) in key {
        binds.push(key_value.clone());
        conditions.push(format!(
            "{} = {}",
            quote_ident(backend, name),
            typed_placeholder(backend, binds.len(), key_value, name, types)
        ));
    }
    let sql = format!(
        "UPDATE {} SET {} = {} WHERE {}",
        quote_ident(backend, table),
        quote_ident(backend, column),
        typed_placeholder(backend, 1, value, column, types),
        conditions.join(" AND ")
    );
    (sql, binds)
}

/// The column types [`build_where`] casts to: only Postgres needs them, and
/// only when there is a condition to cast for.
async fn filter_types(
    pool: &Pool,
    table: &str,
    filters: &[Condition],
) -> Result<ColumnTypes, DbError> {
    if filters.is_empty() {
        return Ok(ColumnTypes::new());
    }
    column_types(pool, table).await
}

/// Count rows matching `filters` (`SELECT COUNT(*)` + the same `WHERE`).
pub(crate) async fn count_rows(
    pool: &Pool,
    table: &str,
    filters: &[Condition],
) -> Result<i64, DbError> {
    let b = backend(pool);
    let types = filter_types(pool, table, filters).await?;
    let (where_sql, binds) = build_where(b, filters, &types);
    let sql = format!(
        "SELECT COUNT(*) FROM {}{}",
        quote_ident(b, table),
        where_sql
    );
    let n = match pool {
        Pool::Sqlite(p) => bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
            .fetch_one(p)
            .await?
            .try_get::<i64, _>(0)?,
        Pool::Postgres(p) => bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
            .fetch_one(p)
            .await?
            .try_get::<i64, _>(0)?,
        Pool::MySql(p) => bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
            .fetch_one(p)
            .await?
            .try_get::<i64, _>(0)?,
    };
    Ok(n)
}

/// How to select a column so that [`decode_cell`] reads it: as it is, or as
/// the server's own text of it for a type without a [`DbValue`] of its own
/// (numeric, dates, uuid, json, arrays, enums…).
fn select_column(backend: DbBackend, name: &str, ty: &str) -> String {
    let col = quote_ident(backend, name);
    let ty = ty.to_lowercase();
    match backend {
        DbBackend::Sqlite => col,
        DbBackend::Postgres => match ty.as_str() {
            "int2" | "int4" | "int8" | "float4" | "float8" | "bool" | "text" | "varchar"
            | "bpchar" | "name" | "bytea" => col,
            _ => format!("CAST({col} AS text) AS {col}"),
        },
        DbBackend::MySql => match ty.as_str() {
            // Unsigned integers and bits decode as such (`decode_mysql_cell`).
            "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "bit" | "float"
            | "double" | "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext"
            | "enum" | "set" | "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob"
            | "longblob" => col,
            "geometry" | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
            | "multipolygon" | "geomcollection" | "geometrycollection" => {
                format!("ST_AsText({col}) AS {col}")
            }
            _ => format!("CAST({col} AS CHAR) AS {col}"),
        },
    }
}

/// The columns of `table` to select, in order; `*` when the catalog does not
/// know the table, whose query then fails with the server's own message.
async fn select_list(pool: &Pool, table: &str) -> Result<String, DbError> {
    let columns: Vec<(String, String)> = match pool {
        Pool::Sqlite(_) => return Ok("*".to_string()),
        Pool::Postgres(p) => {
            // Through a domain to the type it stands for.
            let sql = "SELECT a.attname::text, COALESCE(b.typname, t.typname)::text \
                       FROM pg_catalog.pg_attribute a \
                       JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
                       LEFT JOIN pg_catalog.pg_type b ON b.oid = t.typbasetype \
                       WHERE a.attrelid = to_regclass($1) AND a.attnum > 0 \
                         AND NOT a.attisdropped \
                       ORDER BY a.attnum";
            sqlx::query_as(sql)
                .bind(quote_ident(DbBackend::Postgres, table))
                .fetch_all(p)
                .await?
        }
        Pool::MySql(p) => {
            let sql = "SELECT CAST(column_name AS CHAR), CAST(data_type AS CHAR) \
                       FROM information_schema.columns \
                       WHERE table_schema = DATABASE() AND table_name = ? \
                       ORDER BY ordinal_position";
            sqlx::query_as(sql).bind(table).fetch_all(p).await?
        }
    };
    if columns.is_empty() {
        return Ok("*".to_string());
    }
    let backend = backend(pool);
    Ok(columns
        .iter()
        .map(|(name, ty)| select_column(backend, name, ty))
        .collect::<Vec<_>>()
        .join(", "))
}

/// Fetch one page of a table with optional filtering/sorting. Reads `limit + 1`
/// rows to cheaply learn whether more pages follow, then truncates to `limit`.
pub(crate) async fn fetch_page(pool: &Pool, req: &PageRequest) -> Result<Page, DbError> {
    let b = backend(pool);
    let limit = req.limit.max(1);
    let probe = limit.saturating_add(1);
    let table = quote_ident(b, &req.table);
    let types = filter_types(pool, &req.table, &req.filters).await?;
    let (where_sql, binds) = build_where(b, &req.filters, &types);
    // Postgres returns unordered rows in no stable order: an updated row is
    // written elsewhere in the heap and moves to another page. Order by the
    // primary key, after the user's sort, so pages hold still; a table
    // without one keeps the server's order.
    let order_by = if b == DbBackend::Postgres {
        with_key_order(&req.order_by, primary_key(pool, &req.table).await?)
    } else {
        req.order_by.clone()
    };
    let order_sql = build_order(b, &req.table, &order_by);
    let columns = select_list(pool, &req.table).await?;
    let sql = format!(
        "SELECT {columns} FROM {table}{where_sql}{order_sql} LIMIT {probe} OFFSET {}",
        req.offset
    );

    let mut page = match pool {
        Pool::Sqlite(p) => page_from(
            bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
                .fetch_all(p)
                .await?,
            decode_cell,
        ),
        Pool::Postgres(p) => page_from(
            bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
                .fetch_all(p)
                .await?,
            decode_cell,
        ),
        Pool::MySql(p) => page_from(
            bind_values!(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
                .fetch_all(p)
                .await?,
            decode_mysql_cell,
        ),
    };
    page.offset = req.offset;
    page.has_more = page.rows.len() as u64 > limit;
    page.rows.truncate(limit as usize);
    Ok(page)
}

fn backend(pool: &Pool) -> DbBackend {
    match pool {
        Pool::Sqlite(_) => DbBackend::Sqlite,
        Pool::Postgres(_) => DbBackend::Postgres,
        Pool::MySql(_) => DbBackend::MySql,
    }
}

/// Quote an identifier for safe interpolation. Values are never interpolated —
/// only table/column names, which come from the engine's own catalog.
fn quote_ident(backend: DbBackend, name: &str) -> String {
    match backend {
        DbBackend::MySql => format!("`{}`", name.replace('`', "``")),
        DbBackend::Sqlite | DbBackend::Postgres => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// Positional bind placeholder: `$1, $2, …` for Postgres, `?` elsewhere.
fn placeholder(backend: DbBackend, idx: usize) -> String {
    match backend {
        DbBackend::Postgres => format!("${idx}"),
        DbBackend::Sqlite | DbBackend::MySql => "?".to_string(),
    }
}

/// Escape LIKE wildcards so user input matches literally (with `ESCAPE '!'`).
///
/// `!` rather than `\`: MySQL treats a backslash inside a string literal as an
/// escape, so `ESCAPE '\'` is an unterminated literal there.
fn escape_like(s: &str) -> String {
    s.replace('!', "!!").replace('%', "!%").replace('_', "!_")
}

/// Build the ` WHERE …` clause (with leading space) plus the ordered bind
/// values. Identifiers are quoted; operands are returned for binding, never
/// inlined. Conditions are joined with `AND`. On Postgres a comparison casts
/// its operand to the column's type from `types`, and a pattern match reads
/// the column as text, so both work on dates, UUIDs, enums and the like.
fn build_where(
    backend: DbBackend,
    conds: &[Condition],
    types: &ColumnTypes,
) -> (String, Vec<DbValue>) {
    if conds.is_empty() {
        return (String::new(), Vec::new());
    }
    let mut parts = Vec::with_capacity(conds.len());
    let mut binds = Vec::new();
    let mut idx = 1usize;
    for c in conds {
        let col = quote_ident(backend, &c.column);
        match c.op {
            FilterOp::IsNull => parts.push(format!("{col} IS NULL")),
            FilterOp::IsNotNull => parts.push(format!("{col} IS NOT NULL")),
            FilterOp::Contains | FilterOp::StartsWith | FilterOp::EndsWith => {
                // Case-insensitive contains: PG needs ILIKE; SQLite LIKE is
                // ASCII-insensitive and MySQL LIKE is collation-insensitive.
                // PG has no ILIKE on non-text types (uuid, json, enums…), so
                // the column is read as text there.
                let (subject, like) = if backend == DbBackend::Postgres {
                    (format!("CAST({col} AS text)"), "ILIKE")
                } else {
                    (col, "LIKE")
                };
                let ph = placeholder(backend, idx);
                idx += 1;
                parts.push(format!("{subject} {like} {ph} ESCAPE '!'"));
                let raw = match &c.value {
                    Some(DbValue::Text(s)) => s.clone(),
                    Some(v) => v.display(),
                    None => String::new(),
                };
                let esc = escape_like(&raw);
                let pat = match c.op {
                    FilterOp::Contains => format!("%{esc}%"),
                    FilterOp::StartsWith => format!("{esc}%"),
                    FilterOp::EndsWith => format!("%{esc}"),
                    _ => unreachable!(),
                };
                binds.push(DbValue::Text(pat));
            }
            op => {
                let sym = match op {
                    FilterOp::Eq => "=",
                    FilterOp::Ne => "<>",
                    FilterOp::Gt => ">",
                    FilterOp::Ge => ">=",
                    FilterOp::Lt => "<",
                    FilterOp::Le => "<=",
                    _ => unreachable!(),
                };
                let value = c.value.clone().unwrap_or(DbValue::Null);
                let ph = typed_placeholder(backend, idx, &value, &c.column, types);
                idx += 1;
                parts.push(format!("{col} {sym} {ph}"));
                binds.push(value);
            }
        }
    }
    (format!(" WHERE {}", parts.join(" AND ")), binds)
}

/// `order` followed by the key columns it does not sort by yet, ascending:
/// rows tied under the user's sort, or all rows when there is none, then come
/// in one fixed order.
fn with_key_order(order: &[(String, SortDir)], key: Vec<String>) -> Vec<(String, SortDir)> {
    let mut order = order.to_vec();
    for column in key {
        if !order.iter().any(|(c, _)| *c == column) {
            order.push((column, SortDir::Asc));
        }
    }
    order
}

/// Build the ` ORDER BY …` clause (with leading space), or empty. Columns are
/// named with their table: a bare name would mean the selected text of a
/// column (see [`select_column`]), which sorts `10` before `9`.
fn build_order(backend: DbBackend, table: &str, order: &[(String, SortDir)]) -> String {
    if order.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = order
        .iter()
        .map(|(col, dir)| {
            let d = match dir {
                SortDir::Asc => "ASC",
                SortDir::Desc => "DESC",
            };
            format!(
                "{}.{} {}",
                quote_ident(backend, table),
                quote_ident(backend, col),
                d
            )
        })
        .collect();
    format!(" ORDER BY {}", parts.join(", "))
}

fn sqlite_category(decl: &str) -> TypeCategory {
    // SQLite type affinity is substring-based; bool/date are conventions only.
    let t = decl.to_uppercase();
    if t.contains("BOOL") {
        TypeCategory::Bool
    } else if t.contains("INT") {
        TypeCategory::Number
    } else if t.contains("CHAR") || t.contains("CLOB") || t.contains("TEXT") {
        TypeCategory::Text
    } else if t.contains("DATE") || t.contains("TIME") {
        TypeCategory::Date
    } else if t.contains("REAL")
        || t.contains("FLOA")
        || t.contains("DOUB")
        || t.contains("NUM")
        || t.contains("DEC")
    {
        TypeCategory::Number
    } else if t.is_empty() || t.contains("BLOB") {
        TypeCategory::Bytes
    } else {
        TypeCategory::Other
    }
}

fn pg_category(data_type: &str) -> TypeCategory {
    let t = data_type.to_lowercase();
    if t == "boolean" {
        TypeCategory::Bool
    } else if t.contains("int")
        || t == "numeric"
        || t == "decimal"
        || t == "real"
        || t.contains("double")
        || t.contains("serial")
        || t == "money"
    {
        TypeCategory::Number
    } else if t.contains("char") || t == "text" || t == "citext" || t == "name" {
        TypeCategory::Text
    } else if t.contains("timestamp") || t == "date" || t.contains("time") {
        TypeCategory::Date
    } else if t == "bytea" {
        TypeCategory::Bytes
    } else {
        TypeCategory::Other
    }
}

fn mysql_category(data_type: &str) -> TypeCategory {
    // MySQL has no real boolean (it's tinyint(1)); treat integer-family as Number.
    let t = data_type.to_lowercase();
    if t.contains("int")
        || t == "decimal"
        || t == "numeric"
        || t == "float"
        || t == "double"
        || t == "bit"
    {
        TypeCategory::Number
    } else if t.contains("char") || t.contains("text") || t == "enum" || t == "set" {
        TypeCategory::Text
    } else if t == "date" || t == "datetime" || t == "timestamp" || t == "time" || t == "year" {
        TypeCategory::Date
    } else if t.contains("blob") || t.contains("binary") {
        TypeCategory::Bytes
    } else {
        TypeCategory::Other
    }
}

fn collect_first_column<R: Row>(rows: Vec<R>) -> Result<Vec<String>, DbError>
where
    for<'a> String: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    usize: sqlx::ColumnIndex<R>,
{
    rows.iter()
        .map(|r| Ok(r.try_get::<String, _>(0)?))
        .collect()
}

/// Build a [`Page`] from a result set: column names from the row metadata, and
/// each cell decoded into a [`DbValue`] via `decode`.
fn page_from<R: Row>(rows: Vec<R>, decode: impl Fn(&R, usize) -> DbValue) -> Page {
    let columns: Vec<String> = rows
        .first()
        .map(|r| r.columns().iter().map(|c| c.name().to_string()).collect())
        .unwrap_or_default();

    let rows: Vec<ColumnValueRow> = rows
        .iter()
        .map(|r| (0..r.len()).map(|i| decode(r, i)).collect())
        .collect();

    Page {
        columns,
        rows,
        offset: 0,
        has_more: false,
    }
}

/// Decode a single cell to [`DbValue`] by trying the common scalar types in
/// width order. Engine-specific types come as text already (see
/// [`select_column`]); a value of any other type is
/// [`DbValue::Unsupported`], never `Null`, which only a NULL is.
fn decode_cell<R: Row>(row: &R, i: usize) -> DbValue
where
    for<'a> i64: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    for<'a> i32: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    for<'a> i16: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    for<'a> i8: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    for<'a> f64: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    for<'a> f32: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    for<'a> bool: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    for<'a> String: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    for<'a> Vec<u8>: sqlx::Decode<'a, R::Database> + sqlx::Type<R::Database>,
    usize: sqlx::ColumnIndex<R>,
{
    if let Ok(v) = row.try_get::<Option<i64>, _>(i) {
        return v.map_or(DbValue::Null, DbValue::Int);
    }
    if let Ok(v) = row.try_get::<Option<i32>, _>(i) {
        return v.map_or(DbValue::Null, |n| DbValue::Int(n as i64));
    }
    if let Ok(v) = row.try_get::<Option<i16>, _>(i) {
        return v.map_or(DbValue::Null, |n| DbValue::Int(n as i64));
    }
    if let Ok(v) = row.try_get::<Option<i8>, _>(i) {
        return v.map_or(DbValue::Null, |n| DbValue::Int(n as i64));
    }
    if let Ok(v) = row.try_get::<Option<f64>, _>(i) {
        return v.map_or(DbValue::Null, DbValue::Float);
    }
    if let Ok(v) = row.try_get::<Option<f32>, _>(i) {
        return v.map_or(DbValue::Null, |f| DbValue::Float(f as f64));
    }
    if let Ok(v) = row.try_get::<Option<bool>, _>(i) {
        return v.map_or(DbValue::Null, DbValue::Bool);
    }
    if let Ok(v) = row.try_get::<Option<String>, _>(i) {
        return v.map_or(DbValue::Null, DbValue::Text);
    }
    if let Ok(v) = row.try_get::<Option<Vec<u8>>, _>(i) {
        return v.map_or(DbValue::Null, DbValue::Bytes);
    }
    match row.try_get_raw(i) {
        Ok(raw) if raw.is_null() => DbValue::Null,
        Ok(raw) => DbValue::Unsupported(raw.type_info().to_string()),
        Err(_) => DbValue::Unsupported("?".to_string()),
    }
}

/// [`decode_cell`] for MySQL, whose unsigned integers and bits no signed type
/// takes. One over `i64::MAX` is kept exact as text.
fn decode_mysql_cell(row: &sqlx::mysql::MySqlRow, i: usize) -> DbValue {
    match row.try_get::<Option<u64>, _>(i) {
        Ok(Some(n)) => i64::try_from(n).map_or_else(|_| DbValue::Text(n.to_string()), DbValue::Int),
        _ => decode_cell(row, i),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types() -> ColumnTypes {
        [
            ("at", pg_type_ref("pg_catalog", "timestamp")),
            ("id", pg_type_ref("pg_catalog", "uuid")),
            ("mood", pg_type_ref("my \"app\"", "mood")),
        ]
        .into_iter()
        .map(|(c, t)| (c.to_string(), t))
        .collect()
    }

    fn cond(column: &str, op: FilterOp, value: DbValue) -> Condition {
        Condition {
            column: column.into(),
            op,
            value: Some(value),
        }
    }

    /// Postgres compares a typed column with the typed text only after a
    /// cast, and matches a pattern only against text; the type is quoted.
    #[test]
    fn postgres_filters_cast_to_the_column_type() {
        let conds = [
            cond("at", FilterOp::Gt, DbValue::Text("2024-01-01".into())),
            cond("mood", FilterOp::Eq, DbValue::Text("ok".into())),
            cond("n", FilterOp::Le, DbValue::Int(3)),
            cond("id", FilterOp::Contains, DbValue::Text("ab".into())),
        ];
        let (sql, binds) = build_where(DbBackend::Postgres, &conds, &types());
        assert_eq!(
            sql,
            " WHERE \"at\" > $1::\"pg_catalog\".\"timestamp\" \
             AND \"mood\" = $2::\"my \"\"app\"\"\".\"mood\" \
             AND \"n\" <= $3 \
             AND CAST(\"id\" AS text) ILIKE $4 ESCAPE '!'"
        );
        assert_eq!(binds.len(), 4);
    }

    /// SQLite and MySQL convert on their own and keep the plain SQL.
    #[test]
    fn other_engines_filter_without_casts() {
        let conds = [
            cond("at", FilterOp::Gt, DbValue::Text("2024".into())),
            cond("id", FilterOp::StartsWith, DbValue::Text("ab".into())),
        ];
        let (sql, _) = build_where(DbBackend::Sqlite, &conds, &ColumnTypes::new());
        assert_eq!(sql, " WHERE \"at\" > ? AND \"id\" LIKE ? ESCAPE '!'");
        let (sql, _) = build_where(DbBackend::MySql, &conds, &ColumnTypes::new());
        assert_eq!(sql, " WHERE `at` > ? AND `id` LIKE ? ESCAPE '!'");
    }

    /// An edit of a date or a NULL into it, addressed by a UUID key, casts
    /// both the new value and the key on Postgres.
    #[test]
    fn postgres_updates_cast_the_value_and_the_key() {
        let key = [("id".to_string(), DbValue::Text("a0ee-…".into()))];
        let (sql, binds) = build_update(
            DbBackend::Postgres,
            "t",
            &key,
            "at",
            &DbValue::Null,
            &types(),
        );
        assert_eq!(
            sql,
            "UPDATE \"t\" SET \"at\" = $1::\"pg_catalog\".\"timestamp\" \
             WHERE \"id\" = $2::\"pg_catalog\".\"uuid\""
        );
        assert_eq!(binds, vec![DbValue::Null, key[0].1.clone()]);

        let int_key = [("n".to_string(), DbValue::Int(7))];
        let (sql, _) = build_update(
            DbBackend::Sqlite,
            "t",
            &int_key,
            "at",
            &DbValue::Text("x".into()),
            &ColumnTypes::new(),
        );
        assert_eq!(sql, "UPDATE \"t\" SET \"at\" = ? WHERE \"n\" = ?");
    }

    /// The key orders the rows after the user's sort, once.
    #[test]
    fn the_key_follows_the_user_sort() {
        let key = vec!["id".to_string(), "part".to_string()];
        assert_eq!(
            build_order(DbBackend::Postgres, "t", &with_key_order(&[], key.clone())),
            " ORDER BY \"t\".\"id\" ASC, \"t\".\"part\" ASC"
        );
        let user = [("part".to_string(), SortDir::Desc)];
        assert_eq!(
            build_order(DbBackend::Postgres, "t", &with_key_order(&user, key)),
            " ORDER BY \"t\".\"part\" DESC, \"t\".\"id\" ASC"
        );
        assert_eq!(with_key_order(&user, vec![]), user.to_vec());
    }

    #[test]
    fn a_query_naming_another_server_or_login_is_refused() {
        for url in [
            "postgres://admin@prod-db/app?host=evil.example",
            "postgres://admin@prod-db/app?sslmode=disable&hostaddr=10.0.0.9",
            "postgres://admin@prod-db/app?port=6543",
            "postgres://admin@prod-db/app?user=root",
            "postgres://admin@prod-db/app?password=x",
        ] {
            assert!(refuse_redirecting_query(url).is_err(), "{url}");
        }
    }

    #[test]
    fn a_socket_directory_and_other_options_pass() {
        for url in [
            "postgres://admin@prod-db/app",
            "postgres://admin@prod-db/app?sslmode=require&application_name=termide",
            "postgres:///app?host=/run/postgresql",
            "postgres:///app?host=%2Frun%2Fpostgresql",
        ] {
            assert!(refuse_redirecting_query(url).is_ok(), "{url}");
        }
    }

    /// A type with no value of its own is read as the server's text of it.
    #[test]
    fn other_types_are_selected_as_text() {
        let pg = |ty| select_column(DbBackend::Postgres, "c", ty);
        assert_eq!(pg("int8"), "\"c\"");
        assert_eq!(pg("uuid"), "CAST(\"c\" AS text) AS \"c\"");
        assert_eq!(pg("_int4"), "CAST(\"c\" AS text) AS \"c\"");
        let my = |ty| select_column(DbBackend::MySql, "c", ty);
        assert_eq!(my("BIGINT"), "`c`");
        assert_eq!(my("json"), "CAST(`c` AS CHAR) AS `c`");
        assert_eq!(my("point"), "ST_AsText(`c`) AS `c`");
        assert_eq!(select_column(DbBackend::Sqlite, "c", "DATE"), "\"c\"");
    }
}
