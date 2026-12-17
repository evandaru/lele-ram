use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DrawingArea, DropDown, Entry, GestureClick, Grid,
    Image, Label, Notebook, Orientation, Paned, Popover, ProgressBar, ScrolledWindow, Spinner,
    StringList, TextView, Window, WrapMode,
};
use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DbEngine {
    Sqlite,
    Postgres,
    Mysql,
    Mariadb,
    MongoDb,
    Redis,
    Elasticsearch,
    DuckDb,
    ClickHouse,
    Cassandra,
    Neo4j,
}

#[derive(Clone, Copy)]
pub struct EngineSpec {
    pub kind: DbEngine,
    pub name: &'static str,
    pub cli: &'static str,
    pub default_port: u16,
    pub query_hint: &'static str,
}

pub const ENGINES: &[EngineSpec] = &[
    EngineSpec { kind: DbEngine::Sqlite, name: "SQLite", cli: "sqlite3", default_port: 0, query_hint: "SELECT name, type FROM sqlite_master WHERE type IN ('table','view');" },
    EngineSpec { kind: DbEngine::Postgres, name: "PostgreSQL / Cockroach / Supabase / Neon", cli: "psql", default_port: 5432, query_hint: "SELECT table_schema, table_name FROM information_schema.tables WHERE table_schema='public';" },
    EngineSpec { kind: DbEngine::Mysql, name: "MySQL / PlanetScale / TiDB", cli: "mysql", default_port: 3306, query_hint: "SHOW TABLES;" },
    EngineSpec { kind: DbEngine::Mariadb, name: "MariaDB", cli: "mariadb", default_port: 3306, query_hint: "SHOW TABLES;" },
    EngineSpec { kind: DbEngine::MongoDb, name: "MongoDB / Atlas / FerretDB", cli: "mongosh", default_port: 27017, query_hint: "db.getCollectionNames()" },
    EngineSpec { kind: DbEngine::Redis, name: "Redis / Redis Cloud", cli: "redis-cli", default_port: 6379, query_hint: "INFO keyspace" },
    EngineSpec { kind: DbEngine::Elasticsearch, name: "Elasticsearch / OpenSearch", cli: "curl", default_port: 9200, query_hint: "GET /_cat/indices?v" },
    EngineSpec { kind: DbEngine::DuckDb, name: "DuckDB", cli: "duckdb", default_port: 0, query_hint: "SHOW TABLES;" },
    EngineSpec { kind: DbEngine::ClickHouse, name: "ClickHouse", cli: "clickhouse-client", default_port: 9000, query_hint: "SHOW TABLES;" },
    EngineSpec { kind: DbEngine::Cassandra, name: "Cassandra / ScyllaDB", cli: "cqlsh", default_port: 9042, query_hint: "SELECT keyspace_name FROM system_schema.keyspaces;" },
    EngineSpec { kind: DbEngine::Neo4j, name: "Neo4j", cli: "cypher-shell", default_port: 7687, query_hint: "MATCH (n) RETURN labels(n), count(*) LIMIT 25;" },
];

#[derive(Clone, Debug)]
pub struct ConnProfile {
    pub name: String,
    pub engine_idx: usize,
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
    pub database: String, // or file path for SQLite/DuckDB
    pub env: String,      // Development | Testing | Staging | Production
    pub read_only: bool,
    pub ssl_mode: bool,
}

impl Default for ConnProfile {
    fn default() -> Self {
        Self {
            name: "Local SQLite".into(),
            engine_idx: 0,
            host: "127.0.0.1".into(),
            port: "5432".into(),
            user: "".into(),
            password: "".into(),
            database: "".into(),
            env: "Development".into(),
            read_only: false,
            ssl_mode: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct QueryResult {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub raw: String,
    pub elapsed_ms: u128,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ErTable {
    pub name: String,
    pub cols: Vec<(String, String, bool)>, // (name, type, is_pk)
    pub fks: Vec<(String, String)>,        // (from_col, to_table)
}

fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(".config"))
                .unwrap_or_else(|| PathBuf::from("/tmp"))
        });
    base.join("lele-ram").join("db_profiles.tsv")
}

fn obf_enc(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(s.len() * 2);
    for &b in s.as_bytes() {
        let x = b ^ 0x5A;
        out.push(HEX[(x >> 4) as usize] as char);
        out.push(HEX[(x & 0x0F) as usize] as char);
    }
    out
}

fn obf_dec(s: &str) -> String {
    let bytes: Vec<u8> = (0..s.len())
        .step_by(2)
        .filter_map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .map(|b| b ^ 0x5A)
        .collect();
    String::from_utf8(bytes).unwrap_or_default()
}

fn load_profiles() -> Vec<ConnProfile> {
    let p = config_path();
    let Ok(txt) = fs::read_to_string(&p) else {
        return vec![ConnProfile::default()];
    };
    let mut out = Vec::new();
    for line in txt.lines().filter(|l| !l.trim().is_empty()) {
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() >= 9 {
            out.push(ConnProfile {
                name: c[0].into(),
                engine_idx: c[1].parse().unwrap_or(0).min(ENGINES.len() - 1),
                host: c[2].into(),
                port: c[3].into(),
                user: c[4].into(),
                password: c.get(9).map(|x| obf_dec(x)).unwrap_or_default(),
                database: c[5].into(),
                env: c[6].into(),
                read_only: c[7] == "1",
                ssl_mode: c[8] == "1",
            });
        }
    }
    if out.is_empty() {
        out.push(ConnProfile::default());
    }
    out
}

fn save_profiles(list: &[ConnProfile]) {
    let p = config_path();
    if let Some(par) = p.parent() {
        let _ = fs::create_dir_all(par);
    }
    let mut buf = String::new();
    for pr in list {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        buf.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            clean(&pr.name),
            pr.engine_idx,
            clean(&pr.host),
            clean(&pr.port),
            clean(&pr.user),
            clean(&pr.database),
            clean(&pr.env),
            if pr.read_only { "1" } else { "0" },
            if pr.ssl_mode { "1" } else { "0" },
            obf_enc(&pr.password)
        ));
    }
    let _ = fs::write(p, buf);
}

fn has_cli(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn is_write_query(q: &str) -> bool {
    let u = q.trim_start().to_uppercase();
    for kw in [
        "INSERT", "UPDATE", "DELETE", "DROP", "ALTER", "CREATE", "TRUNCATE", "REPLACE", "FLUSH",
        "SET ", "DEL ",
    ] {
        if u.starts_with(kw) {
            return true;
        }
    }
    false
}

pub fn execute_query(prof: &ConnProfile, query: &str) -> QueryResult {
    let spec = &ENGINES[prof.engine_idx.min(ENGINES.len() - 1)];
    if prof.read_only && is_write_query(query) {
        return QueryResult {
            error: Some("Blocked: Connection is in Read-Only mode.".into()),
            ..Default::default()
        };
    }
    if !has_cli(spec.cli) {
        return QueryResult {
            error: Some(format!(
                "Driver CLI '{}' not found in PATH. Install it to connect to {}.",
                spec.cli, spec.name
            )),
            ..Default::default()
        };
    }

    let t0 = Instant::now();
    let res = match spec.kind {
        DbEngine::Sqlite => {
            if prof.database.trim().is_empty() {
                Err("SQLite database file path is required.".into())
            } else {
                let mut cmd = Command::new("sqlite3");
                if prof.read_only {
                    cmd.arg("-readonly");
                }
                cmd.args(["-header", "-separator", "\t", &prof.database, query]);
                run_cmd(cmd, None)
            }
        }
        DbEngine::DuckDb => {
            let db = if prof.database.trim().is_empty() { ":memory:" } else { &prof.database };
            let mut cmd = Command::new("duckdb");
            if prof.read_only {
                cmd.arg("-readonly");
            }
            cmd.args(["-csv", db, "-c", query]);
            run_cmd(cmd, None)
        }
        DbEngine::Postgres => {
            let mut cmd = Command::new("psql");
            cmd.env("PGPASSWORD", &prof.password);
            cmd.env("PGCONNECT_TIMEOUT", "5");
            if prof.ssl_mode {
                cmd.env("PGSSLMODE", "require");
            }
            let port = if prof.port.is_empty() { "5432" } else { &prof.port };
            cmd.args([
                "-h", &prof.host, "-p", port, "-U", &prof.user, "-d", &prof.database,
                "-A", "-F", "\t", "--pset=footer=off", "-c", query,
            ]);
            run_cmd(cmd, None)
        }
        DbEngine::Mysql | DbEngine::Mariadb => {
            let mut cmd = Command::new(spec.cli);
            if !prof.password.is_empty() {
                cmd.env("MYSQL_PWD", &prof.password);
            }
            let port = if prof.port.is_empty() { "3306" } else { &prof.port };
            cmd.args(["--protocol=TCP", "-h", &prof.host, "-P", port, "-u", &prof.user, "--connect-timeout=5", "--batch"]);
            if prof.ssl_mode {
                cmd.arg("--ssl");
            } else {
                cmd.arg("--skip-ssl");
            }
            if !prof.database.is_empty() {
                cmd.arg(&prof.database);
            }
            cmd.args(["-e", query]);
            run_cmd(cmd, None)
        }
        DbEngine::MongoDb => {
            let port = if prof.port.is_empty() { "27017" } else { &prof.port };
            let uri = if prof.user.is_empty() {
                format!("mongodb://{}:{}/{}", prof.host, port, prof.database)
            } else {
                format!("mongodb://{}:{}@{}:{}/{}", prof.user, prof.password, prof.host, port, prof.database)
            };
            let mut cmd = Command::new("mongosh");
            cmd.args([&uri, "--quiet", "--eval", query]);
            run_cmd(cmd, None)
        }
        DbEngine::Redis => {
            let port = if prof.port.is_empty() { "6379" } else { &prof.port };
            let mut cmd = Command::new("redis-cli");
            cmd.args(["-h", &prof.host, "-p", port]);
            if !prof.password.is_empty() {
                cmd.env("REDISCLI_AUTH", &prof.password);
            }
            for tok in query.split_whitespace() {
                cmd.arg(tok);
            }
            run_cmd(cmd, None)
        }
        DbEngine::Elasticsearch => {
            let port = if prof.port.is_empty() { "9200" } else { &prof.port };
            let mut parts = query.trim().splitn(2, ' ');
            let (method, path) = match (parts.next(), parts.next()) {
                (Some(m), Some(p)) if m == "GET" || m == "POST" || m == "PUT" || m == "DELETE" => (m, p.trim()),
                _ => ("GET", query.trim()),
            };
            let url = format!("http://{}:{}{}", prof.host, port, if path.starts_with('/') { path.to_string() } else { format!("/{}", path) });
            let mut cmd = Command::new("curl");
            cmd.args(["-sS", "-X", method, &url]);
            if !prof.user.is_empty() {
                cmd.args(["-u", &format!("{}:{}", prof.user, prof.password)]);
            }
            run_cmd(cmd, None)
        }
        DbEngine::ClickHouse => {
            let mut cmd = Command::new("clickhouse-client");
            cmd.args(["--host", &prof.host, "--format", "TabSeparatedWithNames", "--query", query]);
            if !prof.user.is_empty() {
                cmd.args(["--user", &prof.user]);
            }
            if !prof.password.is_empty() {
                cmd.args(["--password", &prof.password]);
            }
            if !prof.database.is_empty() {
                cmd.args(["--database", &prof.database]);
            }
            run_cmd(cmd, None)
        }
        DbEngine::Cassandra => {
            let mut cmd = Command::new("cqlsh");
            cmd.arg(&prof.host);
            if !prof.port.is_empty() {
                cmd.arg(&prof.port);
            }
            cmd.args(["-e", query]);
            run_cmd(cmd, None)
        }
        DbEngine::Neo4j => {
            let mut cmd = Command::new("cypher-shell");
            if !prof.user.is_empty() {
                cmd.args(["-u", &prof.user, "-p", &prof.password]);
            }
            cmd.arg(query);
            run_cmd(cmd, None)
        }
    };

    let elapsed_ms = t0.elapsed().as_millis();
    match res {
        Ok(raw) => {
            let (headers, rows) = parse_tabular(&raw);
            QueryResult { headers, rows, raw, elapsed_ms, error: None }
        }
        Err(e) => {
            crate::log_line(&format!("DB ERR ({}): {}", spec.cli, e));
            QueryResult { elapsed_ms, error: Some(e), ..Default::default() }
        }
    }
}

fn run_cmd(mut cmd: Command, stdin_data: Option<&str>) -> Result<String, String> {
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(data) = stdin_data {
        if let Some(mut si) = child.stdin.take() {
            let _ = si.write_all(data.as_bytes());
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let so = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if err.is_empty() { so } else { err })
    }
}

fn parse_tabular(raw: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return (vec![], vec![]);
    }
    if lines[0].contains('\t') {
        let headers: Vec<String> = lines[0].split('\t').map(|s| s.to_string()).collect();
        let rows = lines[1..]
            .iter()
            .take(500)
            .map(|l| l.split('\t').map(|s| s.to_string()).collect())
            .collect();
        return (headers, rows);
    }
    (vec!["Output".into()], lines.into_iter().take(500).map(|l| vec![l.to_string()]).collect())
}

fn list_objects(prof: &ConnProfile) -> Result<Vec<String>, String> {
    let spec = &ENGINES[prof.engine_idx.min(ENGINES.len() - 1)];
    let no_db = prof.database.trim().is_empty();
    let q = match spec.kind {
        DbEngine::Sqlite => "SELECT name FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' ORDER BY name;",
        DbEngine::Postgres => if no_db {
            "SELECT datname FROM pg_database WHERE datistemplate = false ORDER BY datname;"
        } else {
            "SELECT tablename FROM pg_tables WHERE schemaname='public' ORDER BY tablename;"
        },
        DbEngine::Mysql | DbEngine::Mariadb => if no_db { "SHOW DATABASES;" } else { "SHOW TABLES;" },
        DbEngine::DuckDb | DbEngine::ClickHouse => "SHOW TABLES;",
        DbEngine::MongoDb => "db.getCollectionNames().join('\\n')",
        DbEngine::Redis => "KEYS *",
        DbEngine::Elasticsearch => "GET /_cat/indices?h=index",
        DbEngine::Cassandra => "SELECT table_name FROM system_schema.tables;",
        DbEngine::Neo4j => "CALL db.labels();",
    };
    let res = execute_query(prof, q);
    if let Some(e) = res.error {
        return Err(e);
    }
    if !res.rows.is_empty() {
        let skip_hdr = matches!(
            spec.kind,
            DbEngine::Postgres | DbEngine::Mysql | DbEngine::Mariadb | DbEngine::DuckDb | DbEngine::ClickHouse
        ) && res.headers.first().map(|h| h == "Output").unwrap_or(false);
        Ok(res
            .rows
            .into_iter()
            .skip(if skip_hdr { 1 } else { 0 })
            .filter_map(|r| r.into_iter().next())
            .collect())
    } else {
        Ok(res.raw.lines().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
    }
}

fn fetch_er_schema(prof: &ConnProfile, tables: &[String]) -> Vec<ErTable> {
    let kind = ENGINES[prof.engine_idx.min(ENGINES.len() - 1)].kind;
    let mut out = Vec::new();
    for t in tables.iter().take(16) {
        let mut cols = Vec::new();
        let mut fks = Vec::new();
        match kind {
            DbEngine::Sqlite => {
                let r = execute_query(prof, &format!("PRAGMA table_info(\"{}\");", t));
                for row in r.rows {
                    if row.len() >= 6 {
                        cols.push((row[1].clone(), row[2].clone(), row[5] != "0"));
                    }
                }
                let fr = execute_query(prof, &format!("PRAGMA foreign_key_list(\"{}\");", t));
                for row in fr.rows {
                    if row.len() >= 4 {
                        fks.push((row[3].clone(), row[2].clone()));
                    }
                }
            }
            DbEngine::Postgres => {
                let r = execute_query(prof, &format!(
                    "SELECT column_name, data_type FROM information_schema.columns WHERE table_name='{}' ORDER BY ordinal_position;", t
                ));
                for row in r.rows {
                    if row.len() >= 2 {
                        cols.push((row[0].clone(), row[1].clone(), row[0] == "id"));
                    }
                }
            }
            DbEngine::Mysql | DbEngine::Mariadb => {
                let r = execute_query(prof, &format!("DESCRIBE `{}`;", t));
                for row in r.rows {
                    if row.len() >= 4 {
                        cols.push((row[0].clone(), row[1].clone(), row[3] == "PRI"));
                    }
                }
            }
            _ => {}
        }
        out.push(ErTable { name: t.clone(), cols, fks });
    }
    out
}

fn export_result_formatted(res: &QueryResult, table: &str, fmt: &str) -> String {
    let mut s = String::new();
    match fmt {
        "CSV" | "TSV" => {
            let sep = if fmt == "CSV" { "," } else { "\t" };
            s.push_str(&res.headers.join(sep));
            s.push('\n');
            for r in &res.rows {
                for (i, c) in r.iter().enumerate() {
                    if i > 0 { s.push_str(sep); }
                    if fmt == "CSV" {
                        s.push('"');
                        s.push_str(&c.replace('"', "\"\""));
                        s.push('"');
                    } else {
                        s.push_str(c);
                    }
                }
                s.push('\n');
            }
        }
        "JSON" => {
            s.push_str("[\n");
            for (i, r) in res.rows.iter().enumerate() {
                s.push_str("  {");
                for (j, h) in res.headers.iter().enumerate() {
                    if j > 0 { s.push_str(", "); }
                    let v = r.get(j).map(|x| x.as_str()).unwrap_or("");
                    s.push('"'); s.push_str(h); s.push_str("\": \"");
                    s.push_str(&v.replace('"', "\\\"")); s.push('"');
                }
                s.push_str(if i + 1 < res.rows.len() { "},\n" } else { "}\n" });
            }
            s.push(']');
        }
        "SQL" => {
            let cols = res.headers.join(", ");
            for r in &res.rows {
                s.push_str("INSERT INTO "); s.push_str(table); s.push_str(" (");
                s.push_str(&cols); s.push_str(") VALUES (");
                for (i, v) in r.iter().enumerate() {
                    if i > 0 { s.push_str(", "); }
                    s.push('\''); s.push_str(&v.replace('\'', "''")); s.push('\'');
                }
                s.push_str(");\n");
            }
        }
        "Markdown" => {
            s.push_str("| "); s.push_str(&res.headers.join(" | ")); s.push_str(" |\n| ");
            for (i, _) in res.headers.iter().enumerate() {
                if i > 0 { s.push_str(" | "); }
                s.push_str("---");
            }
            s.push_str(" |\n");
            for r in &res.rows {
                s.push_str("| "); s.push_str(&r.join(" | ")); s.push_str(" |\n");
            }
        }
        _ => return res.raw.clone(),
    }
    s
}

fn scan_orm_project(dir: &Path) -> String {
    crate::run_daemon(&["--orm-scan", &dir.to_string_lossy()]).unwrap_or_else(|e| e)
}

fn show_ctx_menu(parent: &impl IsA<gtk4::Widget>, items: Vec<(&str, Box<dyn Fn()>)>) {
    let pop = Popover::new();
    pop.set_parent(parent);
    let mbox = GtkBox::new(Orientation::Vertical, 3);
    for (lbl, f) in items {
        let b = Button::with_label(lbl);
        b.add_css_class("nav-btn");
        b.set_halign(Align::Fill);
        let p_c = pop.clone();
        b.connect_clicked(move |_| {
            p_c.popdown();
            f();
        });
        mbox.append(&b);
    }
    pop.set_child(Some(&mbox));
    pop.popup();
}

fn generate_orm_snippet(er: &ErTable, orm: &str) -> String {
    let mut s = String::new();
    let (hdr, ftr, int_t, str_t, pk_s) = match orm {
        "Prisma" => ("model ", "}\n", "Int", "String", " @id"),
        "Drizzle" => ("export const ", "});\n", "integer", "text", ".primaryKey()"),
        "SQLAlchemy" => ("class ", "\n", "Integer", "String", ", primary_key=True"),
        "Rust (SQLx)" => ("pub struct ", "}\n", "i64", "String", ""),
        "Go (GORM)" => ("type ", "}\n", "int64", "string", ";primaryKey"),
        _ => ("class ", "}\n", "int", "string", ""),
    };
    s.push_str(hdr);
    s.push_str(&er.name);
    match orm {
        "Drizzle" => { s.push_str(" = pgTable('"); s.push_str(&er.name); s.push_str("', {\n"); }
        "SQLAlchemy" => { s.push_str("(Base):\n    __tablename__ = '"); s.push_str(&er.name); s.push_str("'\n"); }
        "Go (GORM)" => s.push_str(" struct {\n"),
        "Laravel Eloquent" => { s.push_str(" extends Model {\n    protected $table = '"); s.push_str(&er.name); s.push_str("';\n"); }
        _ => s.push_str(" {\n"),
    }
    for (c, ty, pk) in &er.cols {
        let t = if ty.to_lowercase().contains("int") { int_t } else { str_t };
        s.push_str("  ");
        s.push_str(c);
        s.push_str(": ");
        s.push_str(t);
        if *pk && !pk_s.is_empty() {
            s.push_str(pk_s);
        }
        s.push('\n');
    }
    s.push_str(ftr);
    s
}

fn spawn_bg_boxed<T: Send + 'static>(
    spinner: Spinner,
    bar: ProgressBar,
    work: Box<dyn FnOnce() -> T + Send>,
    on_done: Box<dyn FnOnce(T)>,
) {
    spinner.set_visible(true);
    spinner.start();
    bar.set_visible(true);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    let mut cb = Some(on_done);
    crate::poll_ui(
        80,
        Box::new(move || {
            if let Ok(res) = rx.try_recv() {
                spinner.stop();
                spinner.set_visible(false);
                bar.set_visible(false);
                if let Some(f) = cb.take() {
                    f(res);
                }
                false
            } else {
                bar.pulse();
                true
            }
        }),
    );
}

#[inline(always)]
fn spawn_bg<T: Send + 'static>(
    spinner: Spinner,
    bar: ProgressBar,
    work: impl FnOnce() -> T + Send + 'static,
    on_done: impl FnOnce(T) + 'static,
) {
    spawn_bg_boxed(spinner, bar, Box::new(work), Box::new(on_done));
}

fn icon_btn(icon: &str, text: &str) -> Button {
    let b = Button::new();
    let hb = GtkBox::new(Orientation::Horizontal, 5);
    hb.append(&Image::from_icon_name(icon));
    hb.append(&Label::new(Some(text)));
    b.set_child(Some(&hb));
    b
}

fn render_grid(grid: &Grid, res: &QueryResult) {
    while let Some(c) = grid.first_child() {
        grid.remove(&c);
    }
    if let Some(err) = &res.error {
        let l = Label::new(Some(err));
        l.set_xalign(0.0);
        l.set_wrap(true);
        grid.attach(&l, 0, 0, 1, 1);
        return;
    }
    if res.headers.is_empty() {
        let l = Label::new(Some("Query executed (0 rows returned)."));
        l.add_css_class("muted");
        grid.attach(&l, 0, 0, 1, 1);
        return;
    }
    let hdr_num = Label::new(Some("#"));
    hdr_num.add_css_class("grid-hdr");
    hdr_num.add_css_class("muted");
    grid.attach(&hdr_num, 0, 0, 1, 1);

    for (ci, h) in res.headers.iter().enumerate() {
        let hl = Label::new(Some(h));
        hl.add_css_class("grid-hdr");
        hl.set_xalign(0.0);
        hl.set_hexpand(true);
        grid.attach(&hl, (ci + 1) as i32, 0, 1, 1);
    }
    for (ri, row) in res.rows.iter().take(200).enumerate() {
        let rl = Label::new(Some(&(ri + 1).to_string()));
        rl.add_css_class("muted");
        rl.set_margin_start(6);
        rl.set_margin_end(6);
        grid.attach(&rl, 0, (ri + 1) as i32, 1, 1);
        for (ci, val) in row.iter().enumerate() {
            let is_null = val.is_empty() || val == "NULL";
            let cl = Label::new(Some(if is_null { "NULL" } else { val }));
            cl.add_css_class(if is_null { "muted" } else { "mono-val" });
            cl.set_xalign(0.0);
            cl.set_margin_start(8);
            cl.set_margin_end(8);
            cl.set_margin_top(4);
            cl.set_margin_bottom(4);
            cl.set_selectable(true);
            cl.set_max_width_chars(36);
            cl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            grid.attach(&cl, (ci + 1) as i32, (ri + 1) as i32, 1, 1);
        }
    }
}

const COL_TYPES: &[&str] = &["INT", "BIGINT", "VARCHAR(255)", "TEXT", "BOOLEAN", "TIMESTAMP", "DECIMAL(10,2)"];

fn show_create_table_modal(
    cp: Rc<dyn Fn() -> ConnProfile>,
    sp: Spinner,
    bar: ProgressBar,
    st: Label,
    on_done: Rc<dyn Fn()>,
) {
    let win = Window::builder().title("Create Table (HeidiSQL Designer)").default_width(540).build();
    let vb = GtkBox::new(Orientation::Vertical, 8);
    vb.set_margin_top(12); vb.set_margin_bottom(12); vb.set_margin_start(12); vb.set_margin_end(12);

    let tbl_e = Entry::new();
    tbl_e.set_placeholder_text(Some("Table name (e.g. users)"));
    vb.append(&Label::new(Some("Table Name:")));
    vb.append(&tbl_e);

    let cols_box = GtkBox::new(Orientation::Vertical, 6);
    let cols_state: Rc<RefCell<Vec<(Entry, DropDown, CheckButton, CheckButton)>>> = Rc::new(RefCell::new(Vec::new()));
    let add_col_row = {
        let cb = cols_box.clone();
        let cs = cols_state.clone();
        move |def_name: &str, def_pk: bool| {
            let row = GtkBox::new(Orientation::Horizontal, 6);
            let ne = Entry::new();
            ne.set_placeholder_text(Some("column_name"));
            ne.set_text(def_name);
            ne.set_hexpand(true);
            let td = DropDown::new(Some(StringList::new(COL_TYPES)), gtk4::Expression::NONE);
            let pk = CheckButton::with_label("PK");
            pk.set_active(def_pk);
            let nn = CheckButton::with_label("NOT NULL");
            nn.set_active(def_pk);
            row.append(&ne); row.append(&td); row.append(&pk); row.append(&nn);
            cb.append(&row);
            cs.borrow_mut().push((ne, td, pk, nn));
        }
    };
    add_col_row("id", true);
    add_col_row("name", false);

    let add_btn = icon_btn("list-add-symbolic", "Add Column");
    {
        let ac = add_col_row.clone();
        add_btn.connect_clicked(move |_| ac("", false));
    }
    let create_btn = icon_btn("document-save-symbolic", "Create Table");
    create_btn.add_css_class("primary-clean-btn");
    let win_c = win.clone();
    create_btn.connect_clicked(move |_| {
        let tname = tbl_e.text().trim().to_string();
        if tname.is_empty() { return; }
        let pr = cp();
        let is_my = matches!(ENGINES[pr.engine_idx].kind, DbEngine::Mysql | DbEngine::Mariadb);
        let mut defs = Vec::new();
        for (ne, td, pk, nn) in cols_state.borrow().iter() {
            let cn = ne.text().trim().to_string();
            if cn.is_empty() { continue; }
            let ty = COL_TYPES[td.selected() as usize];
            let mut d = format!("{} {}", cn, ty);
            if pk.is_active() { d.push_str(" PRIMARY KEY"); }
            if nn.is_active() && !pk.is_active() { d.push_str(" NOT NULL"); }
            defs.push(d);
        }
        win_c.close();
        if defs.is_empty() { return; }
        let q = {
            let mut s = String::from("CREATE TABLE ");
            s.push(if is_my { '`' } else { '"' });
            s.push_str(&tname);
            s.push_str(if is_my { "` (" } else { "\" (" });
            s.push_str(&defs.join(", "));
            s.push_str(");");
            s
        };
        let st_d = st.clone();
        let od = on_done.clone();
        spawn_bg(sp.clone(), bar.clone(), move || execute_query(&pr, &q), move |res| {
            if let Some(e) = res.error {
                st_d.set_text(&format!("Create table error: {}", e));
            } else {
                st_d.set_text("Table created!");
                od();
            }
        });
    });

    let btn_row = GtkBox::new(Orientation::Horizontal, 8);
    btn_row.append(&add_btn);
    btn_row.append(&create_btn);
    vb.append(&cols_box);
    vb.append(&btn_row);
    win.set_child(Some(&vb));
    win.present();
}

fn show_quick_ddl_modal(
    title: &str,
    fields: &[(&str, &str)],
    run_lbl: &str,
    build_sql: Box<dyn Fn(Vec<String>, bool) -> String>,
    cp: Rc<dyn Fn() -> ConnProfile>,
    sp: Spinner,
    bar: ProgressBar,
    st: Label,
    on_done: Rc<dyn Fn()>,
) {
    let win = Window::builder().title(title).default_width(380).build();
    let vb = GtkBox::new(Orientation::Vertical, 8);
    vb.set_margin_top(12); vb.set_margin_bottom(12); vb.set_margin_start(12); vb.set_margin_end(12);
    let mut entries = Vec::new();
    for (lbl, ph) in fields {
        let l = Label::new(Some(lbl)); l.add_css_class("muted"); l.set_xalign(0.0);
        let e = Entry::new(); e.set_placeholder_text(Some(ph));
        vb.append(&l); vb.append(&e);
        entries.push(e);
    }
    let ok = Button::with_label(run_lbl);
    ok.add_css_class("primary-clean-btn");
    let win_c = win.clone();
    ok.connect_clicked(move |_| {
        let vals: Vec<String> = entries.iter().map(|e| e.text().trim().to_string()).collect();
        win_c.close();
        let pr = cp();
        let is_my = matches!(ENGINES[pr.engine_idx].kind, DbEngine::Mysql | DbEngine::Mariadb);
        let q = build_sql(vals, is_my);
        if q.is_empty() { return; }
        let st_d = st.clone();
        let od = on_done.clone();
        spawn_bg(sp.clone(), bar.clone(), move || execute_query(&pr, &q), move |res| {
            if let Some(e) = res.error { st_d.set_text(&format!("Error: {}", e)); }
            else { st_d.set_text("Done."); od(); }
        });
    });
    vb.append(&ok);
    win.set_child(Some(&vb));
    win.present();
}

fn make_mono_tv(editable: bool) -> (ScrolledWindow, TextView) {
    let tv = TextView::new();
    tv.set_editable(editable);
    tv.set_monospace(true);
    let sc = ScrolledWindow::new();
    sc.set_vexpand(true);
    sc.set_child(Some(&tv));
    (sc, tv)
}

pub fn build_db_studio_page() -> GtkBox {
    let root = GtkBox::new(Orientation::Vertical, 0);

    let profiles = Rc::new(RefCell::new(load_profiles()));
    let active_idx = Rc::new(RefCell::new(0usize));
    let objects_list: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let er_tables: Rc<RefCell<Vec<ErTable>>> = Rc::new(RefCell::new(Vec::new()));
    let last_result: Rc<RefCell<QueryResult>> = Rc::new(RefCell::new(QueryResult::default()));
    let active_table = Rc::new(RefCell::new(String::new()));
    let history: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

    // BEEKEEPER STUDIO LAYOUT: Left Entity Sidebar + Center Tabs + Bottom Global Status Bar
    let hpaned = Paned::new(Orientation::Horizontal);
    hpaned.set_vexpand(true);
    hpaned.set_position(255);

    // LEFT SIDEBAR: Connection Switcher + Entity Explorer
    let left_box = GtkBox::new(Orientation::Vertical, 6);
    left_box.add_css_class("sidebar");

    let prof_names: Vec<String> = profiles.borrow().iter().map(|p| format!("{} [{}]", p.name, p.env)).collect();
    let prof_refs: Vec<&str> = prof_names.iter().map(|s| s.as_str()).collect();
    let prof_dd = DropDown::new(Some(StringList::new(&prof_refs)), gtk4::Expression::NONE);

    let conn_row = GtkBox::new(Orientation::Horizontal, 4);
    let new_conn_btn = Button::from_icon_name("list-add-symbolic");
    new_conn_btn.set_tooltip_text(Some("New Connection"));
    let edit_conn_btn = Button::from_icon_name("document-edit-symbolic");
    edit_conn_btn.set_tooltip_text(Some("Edit Connection"));
    let del_conn_btn = Button::from_icon_name("edit-delete-symbolic");
    del_conn_btn.add_css_class("danger-btn");
    del_conn_btn.set_tooltip_text(Some("Delete Connection"));
    let connect_btn = icon_btn("view-refresh-symbolic", "Connect");
    connect_btn.add_css_class("primary-clean-btn");
    connect_btn.set_hexpand(true);
    conn_row.append(&new_conn_btn);
    conn_row.append(&edit_conn_btn);
    conn_row.append(&del_conn_btn);
    conn_row.append(&connect_btn);

    let obj_filter = Entry::new();
    obj_filter.set_placeholder_text(Some("Filter entities..."));
    let ent_hdr = Label::new(Some("ENTITIES"));
    ent_hdr.add_css_class("card-title");
    ent_hdr.set_xalign(0.0);
    let back_dbs_btn = icon_btn("go-previous-symbolic", "All Databases");
    back_dbs_btn.set_visible(false);

    let obj_scroll = ScrolledWindow::new();
    obj_scroll.set_vexpand(true);
    let obj_list_box = GtkBox::new(Orientation::Vertical, 2);
    obj_scroll.set_child(Some(&obj_list_box));

    left_box.append(&prof_dd);
    left_box.append(&conn_row);
    left_box.append(&obj_filter);
    left_box.append(&ent_hdr);
    left_box.append(&back_dbs_btn);
    left_box.append(&obj_scroll);
    hpaned.set_start_child(Some(&left_box));

    // BOTTOM GLOBAL STATUS BAR (Beekeeper Studio style)
    let status_bar = GtkBox::new(Orientation::Horizontal, 10);
    status_bar.add_css_class("status-bar");
    let env_pill = Label::new(Some("DEV"));
    env_pill.add_css_class("pill-normal");
    let spinner = Spinner::new();
    spinner.set_visible(false);
    let status_lbl = Label::new(Some("Select a profile and click Connect."));
    status_lbl.add_css_class("muted");
    status_lbl.set_hexpand(true);
    status_lbl.set_xalign(0.0);
    status_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let load_bar = ProgressBar::new();
    load_bar.set_visible(false);
    load_bar.set_width_request(120);
    load_bar.set_valign(Align::Center);
    let ro_chk = CheckButton::with_label("Read-Only");
    status_bar.append(&env_pill);
    status_bar.append(&spinner);
    status_bar.append(&status_lbl);
    status_bar.append(&load_bar);
    status_bar.append(&ro_chk);

    // CENTER WORKSPACE: Notebook Tabs
    let nb = Notebook::new();
    nb.set_hexpand(true);
    nb.set_vexpand(true);

    // TAB 1: QUERY & RESULTS (HeidiSQL Query + Bottom SQL Log)
    let q_vbox = GtkBox::new(Orientation::Vertical, 6);
    q_vbox.set_margin_top(8);
    q_vbox.set_margin_bottom(8);
    q_vbox.set_margin_start(8);
    q_vbox.set_margin_end(8);
    let q_bar = GtkBox::new(Orientation::Horizontal, 6);
    let run_q_btn = icon_btn("media-playback-start-symbolic", "Run Query");
    run_q_btn.add_css_class("primary-clean-btn");
    let explain_btn = Button::with_label("Explain");
    let fmt_btn = Button::with_label("Format");
    let hist_btn = Button::with_label("History");
    let q_time_lbl = Label::new(Some("Ready"));
    q_time_lbl.add_css_class("muted");
    q_time_lbl.set_hexpand(true);
    q_time_lbl.set_xalign(1.0);
    q_bar.append(&run_q_btn);
    q_bar.append(&explain_btn);
    q_bar.append(&fmt_btn);
    q_bar.append(&hist_btn);
    q_bar.append(&q_time_lbl);

    let (q_edit_sc, q_edit) = make_mono_tv(true);
    q_edit.set_wrap_mode(WrapMode::WordChar);
    q_edit.buffer().set_text(ENGINES[0].query_hint);
    q_edit_sc.set_vexpand(false);
    q_edit_sc.set_min_content_height(130);

    let res_grid = Grid::new();
    res_grid.set_column_spacing(1);
    res_grid.set_row_spacing(1);
    let res_sc = ScrolledWindow::new();
    res_sc.set_vexpand(true);
    res_sc.set_child(Some(&res_grid));
    let (log_sc, sql_log) = make_mono_tv(false);
    log_sc.set_vexpand(false);
    log_sc.set_min_content_height(70);

    let vpan = Paned::new(Orientation::Vertical);
    vpan.set_vexpand(true);
    vpan.set_start_child(Some(&q_edit_sc));
    let bottom_pan = Paned::new(Orientation::Vertical);
    bottom_pan.set_start_child(Some(&res_sc));
    bottom_pan.set_end_child(Some(&log_sc));
    bottom_pan.set_position(220);
    vpan.set_end_child(Some(&bottom_pan));
    vpan.set_position(150);

    q_vbox.append(&q_bar);
    q_vbox.append(&vpan);
    nb.append_page(&q_vbox, Some(&Label::new(Some("Query"))));

    // TAB 2: DATA VIEWER (Beekeeper / HeidiSQL Table Grid)
    let data_vbox = GtkBox::new(Orientation::Vertical, 6);
    data_vbox.set_margin_top(8);
    let data_bar = GtkBox::new(Orientation::Horizontal, 6);
    let data_tbl_lbl = Label::new(Some("Select a table on the left to view rows."));
    data_tbl_lbl.add_css_class("muted");
    data_tbl_lbl.set_hexpand(true);
    data_tbl_lbl.set_xalign(0.0);
    let where_entry = Entry::new();
    where_entry.set_placeholder_text(Some("WHERE filter (e.g. id > 5)"));
    where_entry.set_width_chars(22);
    let page_entry = Entry::new();
    page_entry.set_text("100");
    page_entry.set_width_chars(5);
    let insert_row_btn = icon_btn("list-add-symbolic", "Insert");
    let reload_data_btn = icon_btn("view-refresh-symbolic", "Reload");
    data_bar.append(&data_tbl_lbl);
    data_bar.append(&where_entry);
    data_bar.append(&Label::new(Some("Limit:")));
    data_bar.append(&page_entry);
    data_bar.append(&insert_row_btn);
    data_bar.append(&reload_data_btn);

    let data_grid = Grid::new();
    data_grid.set_column_spacing(1);
    data_grid.set_row_spacing(1);
    let data_sc = ScrolledWindow::new();
    data_sc.set_vexpand(true);
    data_sc.set_child(Some(&data_grid));
    data_vbox.append(&data_bar);
    data_vbox.append(&data_sc);
    nb.append_page(&data_vbox, Some(&Label::new(Some("Data"))));

    // TAB 3: ER DIAGRAM & VISUALIZATION
    let er_vbox = GtkBox::new(Orientation::Vertical, 6);
    er_vbox.set_margin_top(8);
    let er_bar = GtkBox::new(Orientation::Horizontal, 6);
    let er_gen_btn = Button::with_label("Generate ER Diagram from Connected DB");
    er_gen_btn.add_css_class("primary-clean-btn");
    er_bar.append(&er_gen_btn);
    let er_area = DrawingArea::new();
    er_area.set_vexpand(true);
    er_area.set_hexpand(true);
    let er_sc = ScrolledWindow::new();
    er_sc.set_vexpand(true);
    er_sc.set_child(Some(&er_area));
    er_vbox.append(&er_bar);
    er_vbox.append(&er_sc);
    nb.append_page(&er_vbox, Some(&Label::new(Some("ER Diagram"))));

    // TAB 4: IMPORT / EXPORT CENTER
    let ie_vbox = GtkBox::new(Orientation::Vertical, 10);
    ie_vbox.set_margin_top(12);
    ie_vbox.set_margin_start(12);
    ie_vbox.set_margin_end(12);
    let exp_row = GtkBox::new(Orientation::Horizontal, 8);
    let fmt_dd = DropDown::new(Some(StringList::new(&["CSV", "TSV", "JSON", "SQL", "Markdown"])), gtk4::Expression::NONE);
    let exp_path = Entry::new();
    exp_path.set_text("/tmp/lele-db-export.txt");
    exp_path.set_hexpand(true);
    let exp_btn = Button::with_label("Export Last Query Result");
    exp_btn.add_css_class("primary-clean-btn");
    exp_row.append(&fmt_dd);
    exp_row.append(&exp_path);
    exp_row.append(&exp_btn);

    let imp_row = GtkBox::new(Orientation::Horizontal, 8);
    let imp_path = Entry::new();
    imp_path.set_placeholder_text(Some("Path to .sql file to preview & execute..."));
    imp_path.set_hexpand(true);
    let imp_btn = Button::with_label("Preview & Import SQL");
    imp_row.append(&imp_path);
    imp_row.append(&imp_btn);

    let ie_status = Label::new(Some("Export formats: CSV, TSV, JSON, SQL INSERT, Markdown. SQL imports are previewed before execution."));
    ie_status.add_css_class("muted");
    ie_status.set_xalign(0.0);
    ie_vbox.append(&exp_row);
    ie_vbox.append(&imp_row);
    ie_vbox.append(&ie_status);
    nb.append_page(&ie_vbox, Some(&Label::new(Some("Import / Export"))));

    // TAB 5: ORM ECOSYSTEM
    let orm_vbox = GtkBox::new(Orientation::Vertical, 8);
    orm_vbox.set_margin_top(10);
    orm_vbox.set_margin_start(10);
    orm_vbox.set_margin_end(10);
    let orm_bar = GtkBox::new(Orientation::Horizontal, 8);
    let orm_dir = Entry::new();
    orm_dir.set_placeholder_text(Some("Project folder path to detect Prisma, Drizzle, SQLAlchemy, Diesel, GORM, Laravel..."));
    orm_dir.set_hexpand(true);
    let orm_scan_btn = Button::with_label("Detect Project ORM");
    let orm_dd = DropDown::new(Some(StringList::new(&["Prisma", "Drizzle", "SQLAlchemy", "Rust (SQLx)", "Go (GORM)", "Laravel Eloquent"])), gtk4::Expression::NONE);
    let orm_gen_btn = Button::with_label("Generate Models from DB");
    orm_bar.append(&orm_dir);
    orm_bar.append(&orm_scan_btn);
    orm_bar.append(&orm_dd);
    orm_bar.append(&orm_gen_btn);
    let (orm_sc, orm_tv) = make_mono_tv(false);
    orm_vbox.append(&orm_bar);
    orm_vbox.append(&orm_sc);
    nb.append_page(&orm_vbox, Some(&Label::new(Some("ORM Center"))));

    // TAB 6: ADMIN & SERVER STATUS
    let adm_vbox = GtkBox::new(Orientation::Vertical, 8);
    adm_vbox.set_margin_top(10);
    let adm_bar = GtkBox::new(Orientation::Horizontal, 8);
    let (adm_sc, adm_tv) = make_mono_tv(false);
    adm_vbox.append(&adm_bar);
    adm_vbox.append(&adm_sc);
    nb.append_page(&adm_vbox, Some(&Label::new(Some("Admin & Status"))));

    hpaned.set_end_child(Some(&nb));
    root.append(&hpaned);
    root.append(&status_bar);

    // Helper to get active profile
    let cur_prof: Rc<dyn Fn() -> ConnProfile> = {
        let p = profiles.clone();
        let i = active_idx.clone();
        let ro = ro_chk.clone();
        Rc::new(move || -> ConnProfile {
            let mut pr = p.borrow()[*i.borrow()].clone();
            pr.read_only = pr.read_only || ro.is_active();
            pr
        })
    };

    // Profile switcher
    {
        let p = profiles.clone();
        let idx = active_idx.clone();
        let ep = env_pill.clone();
        let ro = ro_chk.clone();
        let qe = q_edit.clone();
        prof_dd.connect_selected_notify(move |d| {
            let s = d.selected() as usize;
            let Ok(list) = p.try_borrow() else { return; };
            if let Some(pr) = list.get(s) {
                *idx.borrow_mut() = s;
                ep.set_text(&pr.env.to_uppercase());
                ep.remove_css_class("pill-normal");
                ep.remove_css_class("pill-critical");
                ep.add_css_class(if pr.env == "Production" { "pill-critical" } else { "pill-normal" });
                ro.set_active(pr.read_only);
                qe.buffer().set_text(ENGINES[pr.engine_idx].query_hint);
            }
        });
    }

    // Profile CRUD: + New, Edit, Del
    let open_profile_modal = {
        let p = profiles.clone();
        let dd = prof_dd.clone();
        let idx = active_idx.clone();
        Rc::new(move |edit_idx: Option<usize>| {
            let existing = edit_idx.and_then(|i| p.borrow().get(i).cloned());
            let win = Window::builder()
                .title(if existing.is_some() { "Edit Connection Profile" } else { "New Connection Profile" })
                .default_width(480)
                .build();
            let vb = GtkBox::new(Orientation::Vertical, 8);
            vb.set_margin_top(14);
            vb.set_margin_bottom(14);
            vb.set_margin_start(14);
            vb.set_margin_end(14);

            let eng_names: Vec<&str> = ENGINES.iter().map(|e| e.name).collect();
            let eng_dd = DropDown::new(Some(StringList::new(&eng_names)), gtk4::Expression::NONE);
            let e_name = Entry::new(); e_name.set_placeholder_text(Some("Profile Name (e.g. Local MySQL)"));
            let e_host = Entry::new();
            let e_port = Entry::new();
            let e_user = Entry::new(); e_user.set_placeholder_text(Some("Username"));
            let e_pass = Entry::new(); e_pass.set_placeholder_text(Some("Password")); e_pass.set_visibility(false);
            let e_db = Entry::new(); e_db.set_placeholder_text(Some("Database name (optional for MySQL/PG) OR .sqlite path"));
            let envs = ["Development", "Testing", "Staging", "Production"];
            let env_dd = DropDown::new(Some(StringList::new(&envs)), gtk4::Expression::NONE);
            let ro_c = CheckButton::with_label("Read-Only Safe Mode");
            let ssl_c = CheckButton::with_label("Require SSL/TLS");
            let test_lbl = Label::new(Some(""));
            test_lbl.add_css_class("muted");
            test_lbl.set_wrap(true);
            test_lbl.set_xalign(0.0);

            if let Some(ref ex) = existing {
                eng_dd.set_selected(ex.engine_idx as u32);
                e_name.set_text(&ex.name);
                e_host.set_text(&ex.host);
                e_port.set_text(&ex.port);
                e_user.set_text(&ex.user);
                e_pass.set_text(&ex.password);
                e_db.set_text(&ex.database);
                env_dd.set_selected(envs.iter().position(|&e| e == ex.env).unwrap_or(0) as u32);
                ro_c.set_active(ex.read_only);
                ssl_c.set_active(ex.ssl_mode);
            } else {
                e_host.set_text("127.0.0.1");
                e_port.set_text("3306");
                eng_dd.set_selected(2); // Default MySQL for convenience
            }

            eng_dd.connect_selected_notify({
                let ep = e_port.clone();
                move |d| {
                    let port = ENGINES[d.selected() as usize].default_port;
                    ep.set_text(&if port == 0 { String::new() } else { port.to_string() });
                }
            });

            for (lbl, w) in [
                ("Engine", eng_dd.upcast_ref::<gtk4::Widget>()),
                ("Profile Name", e_name.upcast_ref()),
                ("Host", e_host.upcast_ref()),
                ("Port", e_port.upcast_ref()),
                ("Username", e_user.upcast_ref()),
                ("Password", e_pass.upcast_ref()),
                ("Database / File Path", e_db.upcast_ref()),
                ("Environment", env_dd.upcast_ref()),
            ] {
                let l = Label::new(Some(lbl));
                l.add_css_class("muted");
                l.set_xalign(0.0);
                vb.append(&l);
                vb.append(w);
            }
            vb.append(&ro_c);
            vb.append(&ssl_c);
            vb.append(&test_lbl);

            let build_prof = {
                let eng_dd = eng_dd.clone();
                let e_name = e_name.clone();
                let e_host = e_host.clone();
                let e_port = e_port.clone();
                let e_user = e_user.clone();
                let e_pass = e_pass.clone();
                let e_db = e_db.clone();
                let env_dd = env_dd.clone();
                let ro_c = ro_c.clone();
                let ssl_c = ssl_c.clone();
                move || ConnProfile {
                    name: if e_name.text().trim().is_empty() { "Connection".into() } else { e_name.text().trim().into() },
                    engine_idx: eng_dd.selected() as usize,
                    host: e_host.text().trim().into(),
                    port: e_port.text().trim().into(),
                    user: e_user.text().trim().into(),
                    password: e_pass.text().to_string(),
                    database: e_db.text().trim().into(),
                    env: envs[env_dd.selected() as usize].into(),
                    read_only: ro_c.is_active(),
                    ssl_mode: ssl_c.is_active(),
                }
            };

            let btn_row = GtkBox::new(Orientation::Horizontal, 8);
            let test_btn = Button::with_label("Test Connection");
            {
                let bp = build_prof.clone();
                let tl = test_lbl.clone();
                test_btn.connect_clicked(move |_| {
                    let pr = bp();
                    tl.set_text("Testing...");
                    match list_objects(&pr) {
                        Ok(items) => tl.set_text(&format!("OK! Found {} databases/objects.", items.len())),
                        Err(e) => tl.set_text(&format!("Failed: {}", e)),
                    }
                });
            }

            let save_btn = Button::with_label("Save Profile");
            save_btn.add_css_class("primary-clean-btn");
            save_btn.set_hexpand(true);
            let p_c = p.clone();
            let dd_c = dd.clone();
            let idx_c = idx.clone();
            let win_c = win.clone();
            save_btn.connect_clicked(move |_| {
                let prof = build_prof();
                let (labels, target_i) = {
                    let mut list = p_c.borrow_mut();
                    let ti = if let Some(ei) = edit_idx.filter(|&i| i < list.len()) {
                        list[ei] = prof;
                        ei
                    } else {
                        list.push(prof);
                        list.len() - 1
                    };
                    save_profiles(&list);
                    let labels: Vec<String> = list.iter().map(|x| format!("{} [{}]", x.name, x.env)).collect();
                    (labels, ti as u32)
                };
                let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
                *idx_c.borrow_mut() = target_i as usize;
                dd_c.set_model(Some(&StringList::new(&refs)));
                dd_c.set_selected(target_i);
                win_c.close();
            });
            btn_row.append(&test_btn);
            btn_row.append(&save_btn);
            vb.append(&btn_row);
            win.set_child(Some(&vb));
            win.present();
        })
    };

    {
        let op = open_profile_modal.clone();
        new_conn_btn.connect_clicked(move |_| op(None));
    }
    {
        let op = open_profile_modal.clone();
        let idx = active_idx.clone();
        edit_conn_btn.connect_clicked(move |_| op(Some(*idx.borrow())));
    }
    {
        let p = profiles.clone();
        let dd = prof_dd.clone();
        let idx = active_idx.clone();
        let st = status_lbl.clone();
        del_conn_btn.connect_clicked(move |_| {
            let cur = *idx.borrow();
            let labels = {
                let mut list = p.borrow_mut();
                if list.len() <= 1 {
                    st.set_text("Cannot delete the last remaining profile.");
                    return;
                }
                if cur < list.len() {
                    list.remove(cur);
                }
                save_profiles(&list);
                list.iter().map(|x| format!("{} [{}]", x.name, x.env)).collect::<Vec<String>>()
            };
            let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
            *idx.borrow_mut() = 0;
            dd.set_model(Some(&StringList::new(&refs)));
            dd.set_selected(0);
            st.set_text("Profile deleted.");
        });
    }

    // Shared HeidiSQL DDL actions (Create Table, Create DB, Add Column)
    let act_create_tbl: Rc<dyn Fn()> = {
        let cp = cur_prof.clone(); let sp = spinner.clone(); let br = load_bar.clone(); let st = status_lbl.clone(); let cb = connect_btn.clone();
        Rc::new(move || {
            let rf: Rc<dyn Fn()> = { let c = cb.clone(); Rc::new(move || c.emit_clicked()) };
            show_create_table_modal(cp.clone(), sp.clone(), br.clone(), st.clone(), rf);
        })
    };
    let act_create_db: Rc<dyn Fn()> = {
        let cp = cur_prof.clone(); let sp = spinner.clone(); let br = load_bar.clone(); let st = status_lbl.clone(); let cb = connect_btn.clone();
        Rc::new(move || {
            let rf: Rc<dyn Fn()> = { let c = cb.clone(); Rc::new(move || c.emit_clicked()) };
            show_quick_ddl_modal("Create Database", &[("Database Name", "e.g. my_db")], "Create", Box::new(|v, _| {
                if v[0].is_empty() { String::new() } else { let mut s = String::from("CREATE DATABASE "); s.push_str(&v[0]); s.push(';'); s }
            }), cp.clone(), sp.clone(), br.clone(), st.clone(), rf);
        })
    };
    let act_add_col: Rc<dyn Fn(String)> = {
        let cp = cur_prof.clone(); let sp = spinner.clone(); let br = load_bar.clone(); let st = status_lbl.clone(); let rdb = reload_data_btn.clone();
        Rc::new(move |t: String| {
            if t.is_empty() { return; }
            let rf: Rc<dyn Fn()> = { let r = rdb.clone(); Rc::new(move || r.emit_clicked()) };
            show_quick_ddl_modal("Add Column", &[("Column Name", "e.g. email"), ("Type", "VARCHAR(255)")], "Add", Box::new(move |v, is_my| {
                if v[0].is_empty() { return String::new(); }
                let ty = if v[1].is_empty() { "TEXT" } else { &v[1] };
                let q = if is_my { '`' } else { '"' };
                let mut s = String::from("ALTER TABLE ");
                s.push(q); s.push_str(&t); s.push(q); s.push_str(" ADD COLUMN ");
                s.push(q); s.push_str(&v[0]); s.push(q); s.push(' '); s.push_str(ty); s.push(';');
                s
            }), cp.clone(), sp.clone(), br.clone(), st.clone(), rf);
        })
    };

    // Render Object Explorer
    let render_objects: Rc<dyn Fn()>;
    {
        let ol = objects_list.clone();
        let lb = obj_list_box.clone();
        let fl = obj_filter.clone();
        let cp = cur_prof.clone();
        let p_ref = profiles.clone();
        let idx_ref = active_idx.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        let dt = data_grid.clone();
        let dtl = data_tbl_lbl.clone();
        let at = active_table.clone();
        let pe = page_entry.clone();
        let lr = last_result.clone();
        let nb_c = nb.clone();
        let cb_btn = connect_btn.clone();
        let bdb = back_dbs_btn.clone();
        let st_r = status_lbl.clone();
        let ac_t = act_create_tbl.clone();
        let ac_d = act_create_db.clone();
        let ac_c = act_add_col.clone();

        render_objects = Rc::new(move || {
            while let Some(ch) = lb.first_child() {
                lb.remove(&ch);
            }
            let pr_now = cp();
            let spec_now = &ENGINES[pr_now.engine_idx];
            let is_db_mode = pr_now.database.trim().is_empty()
                && matches!(spec_now.kind, DbEngine::Mysql | DbEngine::Mariadb | DbEngine::Postgres);
            bdb.set_visible(!pr_now.database.trim().is_empty()
                && matches!(spec_now.kind, DbEngine::Mysql | DbEngine::Mariadb | DbEngine::Postgres));

            let f = fl.text().trim().to_lowercase();
            for obj in ol.borrow().iter().filter(|o| f.is_empty() || o.to_lowercase().contains(&f)).take(300) {
                let b = icon_btn(if is_db_mode { "folder-symbolic" } else { "view-grid-symbolic" }, obj);
                b.add_css_class("nav-btn");
                b.set_halign(Align::Fill);
                let obj_c = obj.clone();
                let cp_c = cp.clone();
                let p_c = p_ref.clone();
                let idx_c = idx_ref.clone();
                let sp_c = sp.clone();
                let bar_c = bar.clone();
                let dt_c = dt.clone();
                let dtl_c = dtl.clone();
                let at_c = at.clone();
                let pe_c = pe.clone();
                let lr_c = lr.clone();
                let nb_in = nb_c.clone();
                let cb_in = cb_btn.clone();
                b.connect_clicked(move |_| {
                    if is_db_mode {
                        if let Some(pr_mut) = p_c.borrow_mut().get_mut(*idx_c.borrow()) {
                            pr_mut.database = obj_c.clone();
                        }
                        cb_in.emit_clicked();
                        return;
                    }
                    *at_c.borrow_mut() = obj_c.clone();
                    let pr = cp_c();
                    let limit = pe_c.text().trim().parse::<u32>().unwrap_or(100);
                    let spec = &ENGINES[pr.engine_idx];
                    let q = match spec.kind {
                        DbEngine::MongoDb => format!("db.getCollection('{}').find().limit({}).toArray()", obj_c, limit),
                        DbEngine::Redis => format!("TYPE {}", obj_c),
                        DbEngine::Elasticsearch => format!("GET /{}/_search?size={}", obj_c, limit),
                        DbEngine::Neo4j => format!("MATCH (n:{}) RETURN n LIMIT {};", obj_c, limit),
                        DbEngine::Mysql | DbEngine::Mariadb => format!("SELECT * FROM `{}` LIMIT {};", obj_c, limit),
                        _ => format!("SELECT * FROM \"{}\" LIMIT {};", obj_c, limit),
                    };
                    dtl_c.set_text(&format!("Loading {}...", obj_c));
                    nb_in.set_current_page(Some(1));
                    let dtl_d = dtl_c.clone();
                    let dt_d = dt_c.clone();
                    let lr_d = lr_c.clone();
                    let oc = obj_c.clone();
                    spawn_bg(sp_c.clone(), bar_c.clone(), move || execute_query(&pr, &q), move |res| {
                        if let Some(e) = &res.error {
                            dtl_d.set_text(&format!("Error: {}", e));
                        } else {
                            dtl_d.set_text(&format!("{} — {} rows ({} ms)", oc, res.rows.len(), res.elapsed_ms));
                        }
                        render_grid(&dt_d, &res);
                        *lr_d.borrow_mut() = res;
                    });
                });

                // Right-click HeidiSQL Context Menu on entity
                let rc_gest = GestureClick::new();
                rc_gest.set_button(3);
                let b_pop = b.clone();
                let obj_rc = obj.clone();
                let cp_rc = cp.clone();
                let sp_rc = sp.clone();
                let bar_rc = bar.clone();
                let st_rc = st_r.clone();
                let cb_rc = cb_btn.clone();
                let ac_t_i = ac_t.clone();
                let ac_d_i = ac_d.clone();
                let ac_c_i = ac_c.clone();
                rc_gest.connect_pressed(move |_, _, _, _| {
                    let refresh_rc: Rc<dyn Fn()> = {
                        let cb_i = cb_rc.clone();
                        Rc::new(move || cb_i.emit_clicked())
                    };
                    let mut items: Vec<(&str, Box<dyn Fn()>)> = Vec::new();
                    if is_db_mode {
                        let f = ac_d_i.clone();
                        items.push(("+ Create Database", Box::new(move || f())));
                    } else {
                        let f1 = ac_t_i.clone();
                        items.push(("+ Create Table", Box::new(move || f1())));
                        let f2 = ac_c_i.clone(); let tbl2 = obj_rc.clone();
                        items.push(("+ Add Column", Box::new(move || f2(tbl2.clone()))));
                        for (lbl, my_kw, pg_kw, msg) in [
                            ("Truncate Table", "TRUNCATE TABLE ", "DELETE FROM ", "Table truncated."),
                            ("Drop Table", "DROP TABLE ", "DROP TABLE ", "Table dropped."),
                        ] {
                            let cp_x = cp_rc.clone(); let sp_x = sp_rc.clone(); let br_x = bar_rc.clone(); let st_x = st_rc.clone(); let rf_x = refresh_rc.clone();
                            let tbl_x = obj_rc.clone();
                            items.push((lbl, Box::new(move || {
                                let pr = cp_x();
                                let is_my = matches!(ENGINES[pr.engine_idx].kind, DbEngine::Mysql | DbEngine::Mariadb);
                                let mut q = String::from(if is_my { my_kw } else { pg_kw });
                                q.push(if is_my { '`' } else { '"' });
                                q.push_str(&tbl_x);
                                q.push_str(if is_my { "`;" } else { "\";" });
                                let st_d = st_x.clone(); let rf_d = rf_x.clone();
                                spawn_bg(sp_x.clone(), br_x.clone(), move || execute_query(&pr, &q), move |_| { st_d.set_text(msg); rf_d(); });
                            })));
                        }
                    }
                    show_ctx_menu(&b_pop, items);
                });
                b.add_controller(rc_gest);
                lb.append(&b);
            }
        });
    }

    // Right-click on empty sidebar area (+ Create Table / + Create Database)
    {
        let g = GestureClick::new();
        g.set_button(3);
        let os = obj_scroll.clone();
        let f1 = act_create_tbl.clone();
        let f2 = act_create_db.clone();
        g.connect_pressed(move |_, _, _, _| {
            let a1 = f1.clone(); let a2 = f2.clone();
            show_ctx_menu(&os, vec![
                ("+ Create Table", Box::new(move || a1())),
                ("+ Create Database", Box::new(move || a2())),
            ]);
        });
        obj_scroll.add_controller(g);
    }

    // Right-click on Data Grid (Insert Row, Add Column, Reload, Copy CSV/JSON, Delete Rows WHERE)
    {
        let g = GestureClick::new();
        g.set_button(3);
        let dsc = data_sc.clone();
        let irb = insert_row_btn.clone();
        let rdb = reload_data_btn.clone();
        let lr = last_result.clone();
        let at = active_table.clone();
        let cp = cur_prof.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        let st = status_lbl.clone();
        let f_col = act_add_col.clone();
        g.connect_pressed(move |_, _, _, _| {
            let b_ins = irb.clone();
            let b_rel = rdb.clone();
            let lr1 = lr.clone(); let at1 = at.clone();
            let lr2 = lr.clone(); let at2 = at.clone();
            let at3 = at.clone(); let fc = f_col.clone();
            let at4 = at.clone(); let cp4 = cp.clone(); let sp4 = sp.clone(); let br4 = bar.clone(); let st4 = st.clone(); let rdb4 = rdb.clone();
            show_ctx_menu(&dsc, vec![
                ("+ Insert Row", Box::new(move || b_ins.emit_clicked())),
                ("Reload Table", Box::new(move || b_rel.emit_clicked())),
                ("Copy as CSV", Box::new(move || {
                    let txt = export_result_formatted(&lr1.borrow(), &at1.borrow(), "CSV");
                    if let Some(d) = gtk4::gdk::Display::default() { d.clipboard().set_text(&txt); }
                })),
                ("Copy as JSON", Box::new(move || {
                    let txt = export_result_formatted(&lr2.borrow(), &at2.borrow(), "JSON");
                    if let Some(d) = gtk4::gdk::Display::default() { d.clipboard().set_text(&txt); }
                })),
                ("+ Add Column", Box::new(move || fc(at3.borrow().clone()))),
                ("Delete Rows (WHERE)...", Box::new(move || {
                    let t = at4.borrow().clone();
                    if t.is_empty() { return; }
                    let rf: Rc<dyn Fn()> = { let r = rdb4.clone(); Rc::new(move || r.emit_clicked()) };
                    show_quick_ddl_modal("Delete Rows", &[("WHERE Condition", "e.g. id = 5")], "Delete Rows", Box::new(move |v, is_my| {
                        if v[0].is_empty() { return String::new(); }
                        if is_my { format!("DELETE FROM `{}` WHERE {};", t, v[0]) }
                        else { format!("DELETE FROM \"{}\" WHERE {};", t, v[0]) }
                    }), cp4.clone(), sp4.clone(), br4.clone(), st4.clone(), rf);
                })),
            ]);
        });
        data_sc.add_controller(g);
    }

    {
        let p = profiles.clone();
        let idx = active_idx.clone();
        let cb = connect_btn.clone();
        back_dbs_btn.connect_clicked(move |_| {
            if let Some(pr_mut) = p.borrow_mut().get_mut(*idx.borrow()) {
                pr_mut.database.clear();
            }
            cb.emit_clicked();
        });
    }
    {
        let ro = render_objects.clone();
        obj_filter.connect_changed(move |_| ro());
    }

    // Connect / Refresh
    {
        let cp = cur_prof.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        let ol = objects_list.clone();
        let ro = render_objects.clone();
        let st = status_lbl.clone();
        connect_btn.connect_clicked(move |_| {
            let pr = cp();
            st.set_text(&format!("Connecting to {}...", pr.name));
            let ol_c = ol.clone();
            let ro_c = ro.clone();
            let st_c = st.clone();
            spawn_bg(sp.clone(), bar.clone(), move || list_objects(&pr), move |res| match res {
                Ok(items) => {
                    st_c.set_text(&format!("Connected — {} objects loaded", items.len()));
                    *ol_c.borrow_mut() = items;
                    ro_c();
                }
                Err(e) => st_c.set_text(&format!("Connection failed: {}", e)),
            });
        });
    }

    // Run Query & Explain
    let exec_editor_query = {
        let cp = cur_prof.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        let qe = q_edit.clone();
        let rtv = res_grid.clone();
        let qtl = q_time_lbl.clone();
        let slog = sql_log.clone();
        let lr = last_result.clone();
        let hist = history.clone();
        move |prefix: &str| {
            let buf = qe.buffer();
            let raw_q = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
            let q = if prefix.is_empty() { raw_q } else { format!("{} {}", prefix, raw_q) };
            hist.borrow_mut().push(q.clone());
            let pr = cp();
            qtl.set_text("Executing...");
            let rtv_c = rtv.clone();
            let qtl_c = qtl.clone();
            let slog_c = slog.clone();
            let lr_c = lr.clone();
            let q_log = q.clone();
            spawn_bg(sp.clone(), bar.clone(), move || execute_query(&pr, &q), move |res| {
                let b = slog_c.buffer();
                let mut end = b.end_iter();
                if let Some(err) = &res.error {
                    qtl_c.set_text(&format!("Error ({} ms)", res.elapsed_ms));
                    b.insert(&mut end, &format!("[ERR {}ms] {} -> {}\n", res.elapsed_ms, q_log.trim(), err));
                } else {
                    qtl_c.set_text(&format!("{} rows in {} ms", res.rows.len(), res.elapsed_ms));
                    b.insert(&mut end, &format!("[OK {}ms] {}\n", res.elapsed_ms, q_log.trim()));
                }
                render_grid(&rtv_c, &res);
                *lr_c.borrow_mut() = res;
            });
        }
    };

    {
        let ex = exec_editor_query.clone();
        run_q_btn.connect_clicked(move |_| ex(""));
    }
    {
        let ex = exec_editor_query.clone();
        explain_btn.connect_clicked(move |_| ex("EXPLAIN"));
    }
    {
        let qe = q_edit.clone();
        fmt_btn.connect_clicked(move |_| {
            let buf = qe.buffer();
            let t = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
            let formatted = t
                .replace(" FROM ", "\nFROM ")
                .replace(" WHERE ", "\nWHERE ")
                .replace(" ORDER BY ", "\nORDER BY ")
                .replace(" LIMIT ", "\nLIMIT ");
            buf.set_text(&formatted);
        });
    }
    {
        let hist = history.clone();
        let slog = sql_log.clone();
        hist_btn.connect_clicked(move |_| {
            let h = hist.borrow().join("\n");
            slog.buffer().set_text(&if h.is_empty() { "No query history yet.".into() } else { h });
        });
    }
    {
        let at = active_table.clone();
        let cp = cur_prof.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        let pe = page_entry.clone();
        let we = where_entry.clone();
        let dt = data_grid.clone();
        let dtl = data_tbl_lbl.clone();
        let lr = last_result.clone();
        reload_data_btn.connect_clicked(move |_| {
            let t = at.borrow().clone();
            if t.is_empty() { return; }
            let pr = cp();
            let limit = pe.text().trim().parse::<u32>().unwrap_or(100);
            let w = we.text().trim().to_string();
            let w_sql = if w.is_empty() { String::new() } else { format!(" WHERE {}", w) };
            let q = match ENGINES[pr.engine_idx].kind {
                DbEngine::Mysql | DbEngine::Mariadb => format!("SELECT * FROM `{}`{} LIMIT {};", t, w_sql, limit),
                _ => format!("SELECT * FROM \"{}\"{} LIMIT {};", t, w_sql, limit),
            };
            let dtl_c = dtl.clone();
            let dt_c = dt.clone();
            let lr_c = lr.clone();
            spawn_bg(sp.clone(), bar.clone(), move || execute_query(&pr, &q), move |res| {
                dtl_c.set_text(&format!("{} — {} rows ({} ms)", t, res.rows.len(), res.elapsed_ms));
                render_grid(&dt_c, &res);
                *lr_c.borrow_mut() = res;
            });
        });
    }
    {
        let at = active_table.clone();
        let lr = last_result.clone();
        let cp = cur_prof.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        let rdb = reload_data_btn.clone();
        insert_row_btn.connect_clicked(move |_| {
            let tbl = at.borrow().clone();
            let cols = lr.borrow().headers.clone();
            if tbl.is_empty() || cols.is_empty() { return; }
            let win = Window::builder().title(&format!("Insert into {}", tbl)).default_width(420).build();
            let vb = GtkBox::new(Orientation::Vertical, 6);
            vb.set_margin_top(12); vb.set_margin_bottom(12); vb.set_margin_start(12); vb.set_margin_end(12);
            let mut entries = Vec::new();
            for c in &cols {
                let l = Label::new(Some(c)); l.add_css_class("muted"); l.set_xalign(0.0);
                let e = Entry::new(); e.set_placeholder_text(Some("Value (leave empty for DEFAULT/NULL)"));
                vb.append(&l); vb.append(&e);
                entries.push((c.clone(), e));
            }
            let ok = icon_btn("list-add-symbolic", "Insert Row");
            ok.add_css_class("primary-clean-btn");
            let win_c = win.clone();
            let cp_c = cp.clone();
            let sp_c = sp.clone();
            let bar_c = bar.clone();
            let rdb_c = rdb.clone();
            ok.connect_clicked(move |_| {
                let mut c_list = Vec::new();
                let mut v_list = Vec::new();
                for (col, e) in &entries {
                    let val = e.text().to_string();
                    if !val.is_empty() {
                        c_list.push(col.clone());
                        v_list.push(format!("'{}'", val.replace('\'', "''")));
                    }
                }
                win_c.close();
                if c_list.is_empty() { return; }
                let pr = cp_c();
                let q = format!("INSERT INTO {} ({}) VALUES ({});", tbl, c_list.join(", "), v_list.join(", "));
                let rdb_d = rdb_c.clone();
                spawn_bg(sp_c.clone(), bar_c.clone(), move || execute_query(&pr, &q), move |_| {
                    rdb_d.emit_clicked();
                });
            });
            vb.append(&ok);
            win.set_child(Some(&vb));
            win.present();
        });
    }

    // ER Diagram generation & Cairo drawing
    {
        let cp = cur_prof.clone();
        let ol = objects_list.clone();
        let ert = er_tables.clone();
        let area = er_area.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        let st = status_lbl.clone();
        er_gen_btn.connect_clicked(move |_| {
            let pr = cp();
            let tbls = ol.borrow().clone();
            let ert_c = ert.clone();
            let area_c = area.clone();
            let st_c = st.clone();
            st.set_text("Inspecting schema for ER diagram...");
            spawn_bg(sp.clone(), bar.clone(), move || fetch_er_schema(&pr, &tbls), move |schemas| {
                st_c.set_text(&format!("ER Diagram generated ({} tables).", schemas.len()));
                *ert_c.borrow_mut() = schemas;
                area_c.queue_draw();
            });
        });
    }
    {
        let ert = er_tables.clone();
        er_area.set_draw_func(move |_, cr, _, _| {
            let tables = ert.borrow();
            if tables.is_empty() {
                cr.set_source_rgb(0.6, 0.6, 0.65);
                cr.move_to(20.0, 30.0);
                let _ = cr.show_text("Click 'Generate ER Diagram from Connected DB' after connecting.");
                return;
            }
            let mut pos: Vec<(&str, f64, f64)> = Vec::new();
            for (i, t) in tables.iter().enumerate() {
                let col = (i % 4) as f64;
                let row = (i / 4) as f64;
                let x = 20.0 + col * 220.0;
                let y = 20.0 + row * 190.0;
                let h = 30.0 + (t.cols.len().min(8) as f64) * 18.0;
                pos.push((t.name.as_str(), x, y));

                cr.set_source_rgb(0.14, 0.16, 0.20);
                let _ = cr.rectangle(x, y, 190.0, h);
                let _ = cr.fill();
                cr.set_source_rgb(0.04, 0.52, 1.0);
                let _ = cr.rectangle(x, y, 190.0, 24.0);
                let _ = cr.fill();
                cr.set_source_rgb(1.0, 1.0, 1.0);
                cr.move_to(x + 8.0, y + 16.0);
                let _ = cr.show_text(&t.name);

                for (ci, (cname, ctype, pk)) in t.cols.iter().take(8).enumerate() {
                    cr.set_source_rgb(if *pk { 1.0 } else { 0.85 }, if *pk { 0.8 } else { 0.88 }, 0.4);
                    cr.move_to(x + 8.0, y + 40.0 + ci as f64 * 17.0);
                    let _ = cr.show_text(&format!("{}{} : {}", if *pk { "PK " } else { "" }, cname, ctype));
                }
            }
            cr.set_source_rgba(0.3, 0.85, 0.45, 0.8);
            cr.set_line_width(1.6);
            for t in tables.iter() {
                if let Some(&(_, x1, y1)) = pos.iter().find(|p| p.0 == t.name) {
                    for (_, target) in &t.fks {
                        if let Some(&(_, x2, y2)) = pos.iter().find(|p| p.0 == target) {
                            cr.move_to(x1 + 190.0, y1 + 14.0);
                            cr.line_to(x2, y2 + 14.0);
                            let _ = cr.stroke();
                        }
                    }
                }
            }
        });
    }

    // Export / Import
    {
        let lr = last_result.clone();
        let fdd = fmt_dd.clone();
        let ep = exp_path.clone();
        let at = active_table.clone();
        let ies = ie_status.clone();
        exp_btn.connect_clicked(move |_| {
            let fmts = ["CSV", "TSV", "JSON", "SQL", "Markdown"];
            let fmt = fmts[fdd.selected() as usize];
            let tbl = {
                let a = at.borrow();
                if a.is_empty() { "exported_table" } else { a.as_str() }.to_string()
            };
            let content = export_result_formatted(&lr.borrow(), &tbl, fmt);
            let p = ep.text().trim().to_string();
            match fs::write(&p, content) {
                Ok(_) => ies.set_text(&format!("Exported {} to {}", fmt, p)),
                Err(e) => ies.set_text(&format!("Export failed: {}", e)),
            }
        });
    }
    {
        let ip = imp_path.clone();
        let qe = q_edit.clone();
        let nb_c = nb.clone();
        let ies = ie_status.clone();
        imp_btn.connect_clicked(move |_| {
            let p = ip.text().trim().to_string();
            match fs::read_to_string(&p) {
                Ok(sql) => {
                    qe.buffer().set_text(&sql);
                    nb_c.set_current_page(Some(0));
                    ies.set_text("Loaded SQL into Query Editor for review. Click 'Run Query' to execute.");
                }
                Err(e) => ies.set_text(&format!("Failed to read file: {}", e)),
            }
        });
    }

    // ORM Inspector & Generator
    {
        let od = orm_dir.clone();
        let otv = orm_tv.clone();
        orm_scan_btn.connect_clicked(move |_| {
            let p = PathBuf::from(od.text().trim());
            otv.buffer().set_text(&scan_orm_project(&p));
        });
    }
    {
        let cp = cur_prof.clone();
        let ol = objects_list.clone();
        let odd = orm_dd.clone();
        let otv = orm_tv.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        orm_gen_btn.connect_clicked(move |_| {
            let pr = cp();
            let tbls = ol.borrow().clone();
            let orms = ["Prisma", "Drizzle", "SQLAlchemy", "Rust (SQLx)", "Go (GORM)", "Laravel Eloquent"];
            let orm = orms[odd.selected() as usize].to_string();
            let otv_c = otv.clone();
            spawn_bg(sp.clone(), bar.clone(), move || fetch_er_schema(&pr, &tbls), move |schemas| {
                let mut out = format!("// Generated {} Models\n\n", orm);
                for s in schemas {
                    out.push_str(&generate_orm_snippet(&s, &orm));
                    out.push('\n');
                }
                otv_c.buffer().set_text(&out);
            });
        });
    }

    // Admin & Server Status
    let run_admin = {
        let cp = cur_prof.clone();
        let sp = spinner.clone();
        let bar = load_bar.clone();
        let atv = adm_tv.clone();
        move |mode: u8| {
            let pr = cp();
            let spec = &ENGINES[pr.engine_idx];
            let q = match (spec.kind, mode) {
                (DbEngine::Mysql | DbEngine::Mariadb, 0) => "SHOW GLOBAL VARIABLES;",
                (DbEngine::Mysql | DbEngine::Mariadb, 1) => "SHOW FULL PROCESSLIST;",
                (DbEngine::Mysql | DbEngine::Mariadb, _) => "SHOW GLOBAL STATUS;",
                (DbEngine::Postgres, 0) => "SHOW ALL;",
                (DbEngine::Postgres, 1) => "SELECT pid, usename, state, query FROM pg_stat_activity;",
                (DbEngine::Postgres, _) => "SELECT version();",
                (DbEngine::Sqlite, 0) => "PRAGMA database_list;",
                (DbEngine::Sqlite, 1) => "PRAGMA table_list;",
                (DbEngine::Sqlite, _) => "SELECT sqlite_version();",
                (DbEngine::Redis, _) => "INFO",
                (DbEngine::MongoDb, _) => "db.serverStatus()",
                _ => spec.query_hint,
            }
            .to_string();
            let atv_c = atv.clone();
            spawn_bg(sp.clone(), bar.clone(), move || execute_query(&pr, &q), move |res| {
                atv_c.buffer().set_text(&if let Some(e) = res.error { e } else { res.raw });
            });
        }
    };
    for (lbl, mode) in [
        ("Variables / Config", 0u8),
        ("Active Processes / Sessions", 1u8),
        ("Server Status / Info", 2u8),
    ] {
        let b = Button::with_label(lbl);
        let ra = run_admin.clone();
        b.connect_clicked(move |_| ra(mode));
        adm_bar.append(&b);
    }

    root
}
