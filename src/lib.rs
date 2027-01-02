use anyhow::{Context, Result};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode as Code},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use chrono::{DateTime, Duration, NaiveDate as Day, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use sqlx::{
    PgConnection as Conn, PgPool, Row,
    postgres::{PgPoolOptions, PgRow},
};
use std::{env, time::Duration as Wait};
use uuid::Uuid;
mod api;
mod business;
mod calendar;
mod import;
mod legacy;
mod trigger;
mod worker;
use api::*;
#[derive(Clone)]
struct App {
    db: PgPool,
    tz: Tz,
    http: reqwest::Client,
    auth: String,
    worker: Option<String>,
    beat: std::sync::Arc<std::sync::atomic::AtomicI64>,
}
#[derive(Clone)]
struct User {
    id: i64,
    email: String,
    request: String,
}
#[derive(Debug)]
struct Error(Code, &'static str);
type Web<T> = Result<T, Error>;
const BAD: Error = Error(Code::BAD_REQUEST, "Invalid input");
const MISSING: Error = Error(Code::NOT_FOUND, "Not found");
const DENIED: Error = Error(Code::FORBIDDEN, "Permission denied");
const UNAUTH: Error = Error(Code::UNAUTHORIZED, "Invalid session");
const DOWN: Error = Error(Code::SERVICE_UNAVAILABLE, "Service unavailable");
const CONFLICT: Error = Error(Code::CONFLICT, "Stale or invalid transition");
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        match e {
            sqlx::Error::RowNotFound => MISSING,
            sqlx::Error::Database(ref d) if d.is_unique_violation() => CONFLICT,
            sqlx::Error::Database(ref d)
                if d.is_check_violation() || d.is_foreign_key_violation() =>
            {
                BAD
            }
            _ => {
                tracing::error!(error=%e,"database failure");
                DOWN
            }
        }
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
async fn audit(c: &mut Conn, user: &User, op: &str, id: i64, data: V) -> Web<()> {
    sqlx::query(
        "INSERT INTO audit(actor,operation,subject,detail,request_id) VALUES($1,$2,$3,$4,$5)",
    )
    .bind(&user.email)
    .bind(op)
    .bind(id)
    .bind(data)
    .bind(&user.request)
    .execute(c)
    .await?;
    Ok(())
}
fn system() -> User {
    User {
        id: 0,
        email: "scheduler".into(),
        request: Uuid::new_v4().to_string(),
    }
}
async fn authenticate(State(s): State<App>, mut r: Request, next: Next) -> Web<Response> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let token = r
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(UNAUTH)?;
    // Delegate signature, expiry and revocation checks before reading the authenticated subject.
    let resp = s
        .http
        .get(&s.auth)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| DOWN)?;
    match resp.status().as_u16() {
        200 => (),
        401 | 403 => return Err(UNAUTH),
        _ => return Err(DOWN),
    }
    let actor = resp.text().await.map_err(|_| DOWN)?;
    let decode = |i| -> Web<V> {
        serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(token.split('.').nth(i).ok_or(UNAUTH)?)
                .map_err(|_| UNAUTH)?,
        )
        .map_err(|_| UNAUTH)
    };
    let sub = decode(1)?;
    let email = sub["sub"].as_str().ok_or(UNAUTH)?;
    if email != actor {
        return Err(UNAUTH);
    }
    let header = decode(0)?;
    let path = r.uri().path().to_owned();
    let level: i64 = if r.method().is_safe() {
        2
    } else if path.ends_with("/forcedRun")
        || path.contains("/admin/")
        || path.ends_with("/event")
        || r.method() == axum::http::Method::DELETE
    {
        4
    } else {
        3
    };
    let id: i64 = sqlx::query_scalar(include_str!("permission.sql"))
        .bind(email)
        .bind(level)
        .bind(header["kid"].as_str().ok_or(UNAUTH)?)
        .fetch_optional(&s.db)
        .await?
        .ok_or(DENIED)?;
    let request = Uuid::new_v4().to_string();
    r.extensions_mut().insert(User {
        id,
        email: email.to_owned(),
        request: request.clone(),
    });
    let resp = next.run(r).await;
    tracing::info!(id, path, request, status = resp.status().as_u16(), "HTTP");
    Ok(resp)
}
async fn ready(State(s): State<App>) -> Web<&'static str> {
    if Utc::now().timestamp() - s.beat.load(std::sync::atomic::Ordering::Relaxed) > 30 {
        return Err(DOWN);
    }
    sqlx::query("SELECT auto_generate FROM services LIMIT 1")
        .execute(&s.db)
        .await?;
    Ok("pong")
}
async fn stop() {
    let mut term =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
    tokio::select! {_=term.recv()=>(),_=tokio::signal::ctrl_c()=>()}
}

async fn pool(options: sqlx::postgres::PgConnectOptions) -> Result<PgPool> {
    let db = PgPoolOptions::new()
        .max_connections(12)
        .acquire_timeout(Wait::from_secs(5))
        .after_connect(|c, _| {
            Box::pin(async move {
                sqlx::query("SET search_path TO dailyschedule")
                    .execute(&mut *c)
                    .await?;
                sqlx::query("SET TIME ZONE 'UTC'").execute(&mut *c).await?;
                sqlx::query("SET lock_timeout='10s'").execute(c).await?;
                Ok(())
            })
        })
        .connect_with(options)
        .await?;

    Ok(db)
}

async fn migrate(db: &PgPool) -> Result<()> {
    sqlx::query("CREATE SCHEMA IF NOT EXISTS dailyschedule")
        .execute(db)
        .await?;
    sqlx::migrate!().run(db).await?;
    Ok(())
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(Wait::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()?)
}

/// Mount only authenticated schedule paths and readiness in the account server.
/// The claim and result interfaces stay private to standalone installations.
pub async fn embedded(
    options: sqlx::postgres::PgConnectOptions,
    account_port: u16,
    auto_migrate: bool,
) -> Result<Router> {
    let db = pool(options).await?;
    let tz = chrono_tz::Asia::Jakarta;
    if auto_migrate {
        migrate(&db).await?;
        install_operations(&db).await?;
        trigger::install_catalog(&db).await?;
    }
    let s = App {
        db,
        tz,
        http: client()?,
        worker: None,
        beat: Default::default(),
        auth: format!("http://127.0.0.1:{account_port}/api/v1/akunkeuangan/test"),
    };
    worker::initialize(&s)
        .await
        .map_err(|err| anyhow::anyhow!("scheduler startup: {err:?}"))?;
    let router = routes(&s)
        .route("/health/dailyschedule", get(ready))
        .with_state(s.clone());
    tokio::spawn(worker::run(s));
    Ok(router)
}

// Seed only a new installation. Never replace an operator's catalog or grants.
async fn install_operations(db: &PgPool) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("LOCK TABLE services IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    if !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM services)")
        .fetch_one(&mut *tx)
        .await?
    {
        sqlx::query(
            "INSERT INTO services(id,name,auto_generate) VALUES (90000001,'iFinTrack',true)",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO definitions(id,service,action,name,rule)
        SELECT 90000000+a.id,90000001,a.id,
            CASE a.bean WHEN 'GenerateDailySchedule' THEN 'Buat jadwal hingga hari kerja berikutnya' ELSE 'Publikasikan jadwal hari ini' END,
            jsonb_build_object('start','2020-01-01','time',CASE a.bean WHEN 'GenerateDailySchedule' THEN '08:00:00' ELSE '08:15:00' END,'frequency','DAILY','manual',true)
        FROM actions a WHERE a.bean IN ('GenerateDailySchedule','PublishDailySchedule')").execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

fn routes(s: &App) -> Router<App> {
    let routes = Router::new()
        .route("/ping", get(ready))
        .route("/business-services", get(services))
        .route("/daily-schedule-event-actions", get(actions))
        .route("/event/ds", get(list))
        .route("/event/scheduled", get(list))
        .route("/event", put(definition))
        .route("/scheduledEvent/{id}", get(detail).delete(remove))
        .route("/scheduledEvent/triggerEvent", post(change))
        .route("/scheduledEvent/triggerEvent/forcedRun", post(change))
        .route("/scheduledEvent/repeat", post(change))
        .route("/scheduledEvent/postponeEvents", put(change))
        .route("/admin/application", post(application))
        .route("/admin/dependencies/{id}", put(links))
        .route("/admin/reconcile/{key}", post(reconcile))
        .route("/admin/restart", post(change))
        .route("/admin/transfer", post(change))
        .route("/admin/schedule/{op}", post(schedule))
        .route("/admin/event/{id}", delete(disable))
        .route_layer(middleware::from_fn_with_state(s.clone(), authenticate));
    Router::new().nest("/dailyschedule", routes)
}

pub async fn cli() -> Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let mode = env::args().nth(1).unwrap_or_else(|| "serve".into());
    let port: u16 = env::var("PORT")
        .or_else(|_| env::var("SERVER_PORT"))
        .unwrap_or_else(|_| "9092".into())
        .parse()?;
    let http = client()?;
    if mode == "health" {
        http.get(format!("http://127.0.0.1:{port}/health/ready"))
            .send()
            .await?
            .error_for_status()?;
        return Ok(());
    }
    let db = pool(env::var("DATABASE_URL")?.parse()?).await?;
    let tz = env::var("BUSINESS_TZ")
        .unwrap_or_else(|_| "Asia/Jakarta".into())
        .parse::<Tz>()?;
    if mode == "migrate" {
        return migrate(&db).await;
    }
    if matches!(mode.as_str(), "demo" | "import" | "dry-run") {
        return import::load(&db, tz, &mode).await;
    }
    anyhow::ensure!(
        mode == "serve",
        "use serve, migrate, demo, dry-run or import"
    );
    let base = env::var("AKUN_API_HOST").context("Set trusted AKUN_API_HOST")?;
    let url = reqwest::Url::parse(&base)?;
    anyhow::ensure!(
        matches!(url.scheme(), "https" | "http")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "invalid account API"
    );
    let worker = env::var("DISPATCH_TOKEN").ok().filter(|x| !x.is_empty());
    anyhow::ensure!(
        worker.as_ref().is_none_or(|k| k.len() >= 40),
        "DISPATCH_TOKEN too short"
    );
    let s = App {
        db,
        tz,
        http,
        worker,
        auth: format!("{}/api/v1/akunkeuangan/test", base.trim_end_matches('/')),
        beat: Default::default(),
    };
    sqlx::query("SELECT auto_generate FROM services LIMIT 1")
        .execute(&s.db)
        .await?;
    let app = routes(&s)
        .route("/health/live", get(|| async { "ok" }))
        .route("/health/ready", get(ready))
        .route("/internal/claim", post(worker::claim))
        .route("/internal/pairs/{key}", get(business::pairs))
        .route("/internal/result/{id}", post(worker::result))
        .with_state(s.clone());
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!(port, "scheduler online");
    tokio::select! {r=axum::serve(listener,app).with_graceful_shutdown(stop()).into_future()=>r?,_=worker::run(s)=>anyhow::bail!("worker exited")}
    Ok(())
}
