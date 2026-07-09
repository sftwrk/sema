# Sema first-party Python bridges

Ready-made "glue" scripts for Sema's pluggable capabilities (LANGUAGE §3.6, §5.52),
so you don't have to write the driver boilerplate yourself. Each exposes a single
`run(...)` function matching the capability's `(op, sql, params)` contract.

| File | Backend | Register with | Install |
|---|---|---|---|
| `psycopg_bridge.py` | PostgreSQL | `@provides("db")` → `python.call("psycopg_bridge", "run", …)` | `pip install "psycopg[binary]"` |
| `mysql_bridge.py` | MySQL / MariaDB | `@provides("db")` → `python.call("mysql_bridge", "run", …)` | `pip install mysql-connector-python` |

## Use

Put this directory on your `PYTHONPATH` (or copy the file into your project), set
`[db] url = "postgres://…"` (or `mysql://…`) in `sema.toml`, and add the provider:

```sema
import python

@provides("db")
def postgres(op: str, sql: str, params: list) -> any !{net.connect}:
    return python.call("psycopg_bridge", "run", [config.get("db.url"), op, sql, params])
```

All `db.exec` / `db.query` / `db.read` / `db.insert` / `db.count` calls now run
against your server instead of the built-in SQLite. Reads return `list[dict]`,
writes return the affected row count.

The contract is deliberately tiny — `run(dsn, op, sql, params) -> rows | count` —
so a native binding or an HTTP database is the same shape; these two are just the
common cases pre-written.
