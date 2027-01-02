use super::*;
use axum::http::Uri;
use std::fmt::Write;
pub async fn services(State(s): State<App>, Extension(u): Extension<User>) -> Web<Json<Vec<V>>> {
    let today = Utc::now().with_timezone(&s.tz).date_naive();
    Ok(Json(sqlx::query_scalar("SELECT jsonb_build_object('id',id,'displayName',name,'operatingDay',coalesce(operating_day,$2)) FROM services WHERE members IS NULL OR $1=ANY(members) ORDER BY id").bind(u.id).bind(today).fetch_all(&s.db).await?))
}
pub async fn actions(State(s): State<App>) -> Web<Json<Vec<V>>> {
    let mut items:Vec<V>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'displayName',name,'name',name,'beanName',bean,'timeout',timeout,'triggerName',trigger_name,'nonTransactional',non_transactional) FROM actions ORDER BY id").fetch_all(&s.db).await?;
    for item in &mut items {
        let bean = item["beanName"].as_str().ok_or(DOWN)?;
        let external = trigger::needs_dispatch(bean);
        item["actionCode"] = json!(trigger::action_code(bean));
        item["external"] = json!(external);
        item["dispatchConfigured"] = json!(external && s.worker.is_some());
    }
    Ok(Json(items))
}
pub async fn access(c: &mut Conn, u: &User, service: i64) -> Web<()> {
    sqlx::query(
        "SELECT id FROM services WHERE id=$1 AND (members IS NULL OR $2=ANY(members)) FOR UPDATE",
    )
    .bind(service)
    .bind(u.id)
    .fetch_one(c)
    .await?;
    Ok(())
}
pub async fn event(c: &mut Conn, u: &User, id: i64) -> Web<V> {
    let row=sqlx::query("SELECT d.*,s.name AS business FROM details d JOIN services s ON d.service=s.id WHERE d.id=$1 AND (members IS NULL OR $2=ANY(members))").bind(id).bind(u.id).fetch_one(c).await?;
    let mut v = payload(&row);
    v["businessService"] =
        json!({"id":row.get::<i64,_>("service"),"displayName":row.get::<String,_>("business")});
    Ok(v)
}
pub fn payload(r: &PgRow) -> V {
    let deps = r.get::<V, _>("deps");
    json!({"id":r.get::<i64,_>("id"),"name":r.get::<String,_>("name"),"status":r.get::<String,_>("status"),"scheduledTime":r.get::<DateTime<Utc>,_>("due"),
 "executionTime":r.get::<Option<DateTime<Utc>>,_>("executed"),"scheduleDay":r.get::<Day,_>("day"),"version":r.get::<i64,_>("version"),
 "businessServiceId":r.get::<i64,_>("service"),"dailyScheduleEvent":r.get::<i64,_>("definition"),"locked":r.get::<bool,_>("locked"),"hidden":r.get::<bool,_>("hidden"),"applicationEvent":r.get::<Option<String>,_>("application_event"),
 "nonTransactional":r.get::<bool,_>("non_transactional"),"triggerName":r.get::<Option<String>,_>("trigger_name"),
 "dailySchedule":{"day":r.get::<Day,_>("day"),"status":r.get::<&str,_>("instance_status")},
 "timeoutSeconds":r.get::<i32,_>("timeout"),"eventAction":{"id":r.get::<i64,_>("action"),"name":r.get::<String,_>("action_name"),"beanName":r.get::<String,_>("bean"),"timeout":r.get::<i32,_>("timeout")},
 "parameters":r.get::<V,_>("parameters"),"dependencies":deps,"dependsOnEvents":deps,"repeatOf":r.get::<Option<i64>,_>("repeat_of")})
}
pub async fn detail(
    State(s): State<App>,
    Extension(u): Extension<User>,
    Path(id): Path<i64>,
) -> Web<Json<V>> {
    let mut c = s.db.acquire().await?;
    Ok(Json(event(&mut c, &u, id).await?))
}
#[derive(Deserialize)]
pub struct Filter {
    _batch: i64,
    #[serde(rename = "_maxItems")]
    max: i64,
    _scheduleday: Option<String>,
    _business_service: Option<i64>,
    #[serde(rename = "Istatus")]
    status: Option<String>,
}
fn table(cols: &str) -> String {
    cols.split_whitespace()
        .map(|c| {
            let (name, t) = c.split_once(':').unwrap();
            format!("Name={name};Type={t};Visibility=3")
        })
        .collect::<Vec<_>>()
        .join("\t")
        + "\n"
}
fn clean(v: &str) -> String {
    v.replace(['\t', '\n', '\r'], " ")
}
const STATES: [&str; 6] = [
    "AWAITING_TRIGGER",
    "PENDING_DEPENDENCIES",
    "IN_PROGRESS",
    "DONE",
    "FAILED",
    "DELETED",
];
pub async fn list(
    State(s): State<App>,
    Extension(u): Extension<User>,
    uri: Uri,
    h: HeaderMap,
    Query(q): Query<Filter>,
) -> Web<String> {
    if !(1..=10000).contains(&q._batch) || !(1..=10000).contains(&q.max) {
        return Err(BAD);
    }
    if let Some(accept) = h.get("accept").and_then(|a| a.to_str().ok())
        && !accept.split(',').any(|a| {
            matches!(
                a.split(';').next().unwrap().trim(),
                "text/plain" | "text/*" | "*/*"
            )
        })
    {
        return Err(Error(Code::NOT_ACCEPTABLE, "Expected text/plain"));
    }
    let mut out;
    if uri.path().ends_with("/ds") {
        out = table(
            "id:4 name:1 business_service:4 eventaction:1 eventactionbean:1 enabled:4 rule:6",
        );
        let rows=sqlx::query("SELECT d.*,a.name AS label,a.bean FROM definitions d JOIN services s ON s.id=d.service JOIN actions a ON a.id=d.action WHERE ($1::bigint IS NULL OR service=$1) AND (members IS NULL OR $2=ANY(members)) ORDER BY d.id LIMIT $3").bind(q._business_service).bind(u.id).bind(q.max).fetch_all(&s.db).await?;
        for r in rows {
            writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                r.get::<i64, _>("id"),
                clean(r.get("name")),
                r.get::<i64, _>("service"),
                clean(r.get("label")),
                clean(r.get("bean")),
                u8::from(r.get::<bool, _>("enabled")),
                r.get::<V, _>("rule")
            )
            .unwrap()
        }
    } else {
        let day = q
            ._scheduleday
            .map(|d| {
                if d.len() != 8 {
                    return Err(BAD);
                }
                Day::parse_from_str(&d, "%Y%m%d").map_err(|_| BAD)
            })
            .transpose()?;
        let statuses: Vec<&str> = q
            .status
            .as_ref()
            .map_or_else(|| STATES.to_vec(), |v| v.split(',').collect());
        if statuses.iter().any(|v| !STATES.contains(v)) {
            return Err(BAD);
        }
        out = table(
            "id:4 scheduled_time:2 scheduleddatetime:2 executiondatetime:2 name:1 status:6 eventaction:1 eventactionbean:1 scheduleday:2 dailyschedulestatus:6 business_service:4 visible_to:6 hasdependencies:4 islocked:4",
        );
        let mut tx = s.db.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let mut offset = 0;
        while offset < q.max {
            let rows=sqlx::query("SELECT d.id,d.due,d.executed,d.name,d.status,d.action_name,d.bean,d.day,d.instance_status,d.service,d.locked,d.deps<>'[]'::jsonb AS hasdeps,s.members IS NULL AS unrestricted FROM details d JOIN services s ON d.service=s.id WHERE ($1::date IS NULL OR day=$1) AND ($2::bigint IS NULL OR d.service=$2) AND status=ANY($3) AND (members IS NULL OR $4=ANY(members)) ORDER BY due,d.id LIMIT $5 OFFSET $6").bind(day).bind(q._business_service).bind(&statuses).bind(u.id).bind((q.max-offset).min(q._batch)).bind(offset).fetch_all(&mut *tx).await?;
            if rows.is_empty() {
                break;
            }
            offset += rows.len() as i64;
            for r in rows {
                let due: DateTime<Utc> = r.get("due");
                let local =
                    |v: DateTime<Utc>| v.with_timezone(&s.tz).format("%Y-%m-%d %H:%M").to_string();
                writeln!(
                    out,
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    r.get::<i64, _>("id"),
                    due.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    local(due),
                    r.get::<Option<DateTime<Utc>>, _>("executed")
                        .map(local)
                        .unwrap_or_default(),
                    clean(r.get("name")),
                    r.get::<&str, _>("status"),
                    clean(r.get("action_name")),
                    clean(r.get("bean")),
                    r.get::<Day, _>("day"),
                    r.get::<&str, _>("instance_status"),
                    r.get::<i64, _>("service"),
                    if r.get("unrestricted") { "ALL" } else { "CSD" },
                    u8::from(r.get::<bool, _>("hasdeps")),
                    u8::from(r.get::<bool, _>("locked"))
                )
                .unwrap();
            }
        }
        tx.commit().await?;
    }
    Ok(out)
}
pub async fn definition(
    State(s): State<App>,
    Extension(u): Extension<User>,
    Json(body): Json<V>,
) -> Web<Json<V>> {
    let mut c = s.db.begin().await?;
    let x = legacy::decode(&body, Utc::now().with_timezone(&s.tz).date_naive())?;
    access(&mut c, &u, x.service).await?;
    if s.worker.is_none() {
        let bean: String = sqlx::query_scalar("SELECT bean FROM actions WHERE id=$1")
            .bind(x.action)
            .fetch_one(&mut *c)
            .await?;
        if trigger::needs_dispatch(&bean) {
            return Err(Error(Code::CONFLICT, "External action has no dispatcher"));
        }
    }
    calendar::save(&mut c, &x).await?;
    calendar::validate(&mut c, x.service).await?;
    audit(&mut c, &u, "definition", x.id, json!({"service":x.service})).await?;
    c.commit().await?;
    Ok(Json(body))
}
pub async fn disable(
    State(s): State<App>,
    Extension(u): Extension<User>,
    Path(id): Path<i64>,
) -> Web<Code> {
    let mut c = s.db.begin().await?;
    let service = sqlx::query_scalar("SELECT service FROM definitions WHERE id=$1")
        .bind(id)
        .fetch_one(&mut *c)
        .await?;
    access(&mut c, &u, service).await?;
    sqlx::query("UPDATE definitions SET enabled=false WHERE id=$1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    calendar::validate(&mut c, service).await?;
    audit(&mut c, &u, "disable", id, json!({})).await?;
    c.commit().await?;
    Ok(Code::NO_CONTENT)
}
#[derive(Deserialize)]
pub struct Schedule {
    service: i64,
    day: Day,
    definition: Option<i64>,
}
pub async fn schedule(
    State(s): State<App>,
    Extension(u): Extension<User>,
    Path(op): Path<String>,
    Json(x): Json<Schedule>,
) -> Web<Json<V>> {
    let mut c = s.db.begin().await?;
    access(&mut c, &u, x.service).await?;
    let result = if op == "next" {
        let r = sqlx::query_scalar(
            "SELECT rule FROM definitions WHERE service=$1 AND id=$2 AND enabled",
        )
        .bind(x.service)
        .bind(x.definition.ok_or(BAD)?)
        .fetch_one(&mut *c)
        .await?;
        let rule: calendar::Rule = serde_json::from_value(r).map_err(|_| BAD)?;
        json!({"day":rule.next_run(x.day,&calendar::calendar(&mut c,x.service).await?)?})
    } else {
        let count = calendar::generate(&mut c, s.tz, x.service, x.day, &op).await?;
        json!({"day":x.day,"count":count})
    };
    audit(&mut c, &u, &op, x.service, result.clone()).await?;
    c.commit().await?;
    Ok(Json(result))
}
pub async fn remove(
    State(s): State<App>,
    Extension(u): Extension<User>,
    Path(id): Path<i64>,
) -> Web<Code> {
    let n = sqlx::query(
        "UPDATE events SET status='DELETED',version=version+1 FROM services s WHERE events.id=$1 AND s.id=service AND (members IS NULL OR $2=ANY(members)) AND status IN ('AWAITING_TRIGGER','PENDING_DEPENDENCIES') AND NOT locked AND NOT forced",
    );
    let mut c = s.db.begin().await?;
    if n.bind(id)
        .bind(u.id)
        .execute(&mut *c)
        .await?
        .rows_affected()
        == 0
    {
        return Err(CONFLICT);
    }
    audit(&mut c, &u, "delete", id, json!({})).await?;
    c.commit().await?;
    Ok(Code::NO_CONTENT)
}
async fn update(c: &mut Conn, u: &User, op: &str, x: &V) -> Web<V> {
    let id = x["id"].as_i64().ok_or(BAD)?;
    let row=sqlx::query("SELECT e.* FROM events e JOIN services s ON e.service=s.id WHERE e.id=$1 AND (members IS NULL OR $2=ANY(members)) FOR UPDATE OF e").bind(id).bind(u.id).fetch_one(&mut *c).await?;
    let version: i64 = row.get("version");
    if x.get("version")
        .is_some_and(|v| v.as_i64() != Some(version))
        || row.get::<bool, _>("locked")
    {
        return Err(CONFLICT);
    }
    let status: &str = row.get("status");
    let new_time =
        || serde_json::from_value::<DateTime<Utc>>(x["scheduledTime"].clone()).map_err(|_| BAD);
    let mut target = id;
    if matches!(op, "repeat" | "transfer" | "restart")
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM attempts WHERE event=$1 AND response->>'reconcile'='true')",
        )
        .bind(id)
        .fetch_one(&mut *c)
        .await?
    {
        return Err(Error(
            Code::CONFLICT,
            "Reconcile timed-out effect before retry",
        ));
    }
    if matches!(op, "repeat" | "transfer") {
        if !matches!(status, "DONE" | "FAILED") {
            return Err(CONFLICT);
        }
        let due = new_time()?;
        target=sqlx::query_scalar("INSERT INTO events(service,definition,name,day,action,parameters,due,repeat_of) SELECT service,definition,name,day,action,parameters,$2,id FROM events WHERE id=$1 RETURNING id").bind(id).bind(due).fetch_one(&mut *c).await?;
        sqlx::query(
            "INSERT INTO dependencies SELECT $1,prerequisite FROM dependencies WHERE event=$2",
        )
        .bind(target)
        .bind(id)
        .execute(&mut *c)
        .await?;
        if op == "transfer" {
            sqlx::query("UPDATE dependencies SET prerequisite=$1 WHERE prerequisite=$2 AND event IN (SELECT id FROM events WHERE status IN ('PENDING_DEPENDENCIES','AWAITING_TRIGGER') FOR UPDATE)").bind(target).bind(id).execute(&mut *c).await?;
        }
        sqlx::query("UPDATE events SET version=version+1 WHERE id=$1")
            .bind(id)
            .execute(&mut *c)
            .await?;
    } else {
        let force = op == "forcedRun";
        if !((status == "AWAITING_TRIGGER" && op != "restart" && !row.get::<bool, _>("forced"))
            || status == "PENDING_DEPENDENCIES" && force
            || status == "FAILED" && op == "restart")
        {
            return Err(CONFLICT);
        }
        if op == "postponeEvents" {
            let due = new_time()?;
            if due <= Utc::now() {
                return Err(BAD);
            }
            sqlx::query("UPDATE events SET due=$2,manual=false,version=version+1 WHERE id=$1")
                .bind(id)
                .bind(due)
                .execute(&mut *c)
                .await?;
        } else {
            sqlx::query("UPDATE events SET due=now(),forced=$2,manual=false,status='AWAITING_TRIGGER',executed=NULL,version=version+1 WHERE id=$1").bind(id).bind(force).execute(&mut *c).await?;
        }
    }
    audit(c, u, op, target, json!({"source":id,"priorStatus":status})).await?;
    event(c, u, target).await
}
pub async fn change(
    State(s): State<App>,
    Extension(u): Extension<User>,
    uri: Uri,
    h: HeaderMap,
    Json(x): Json<V>,
) -> Web<Json<V>> {
    let op = uri.path().rsplit('/').next().ok_or(BAD)?;
    if matches!(op, "repeat" | "transfer" | "restart")
        && x.get("version").is_none()
        && !h.contains_key("idempotency-key")
    {
        return Err(Error(
            Code::BAD_REQUEST,
            "Expected event version or Idempotency-Key",
        ));
    }
    let mut c = s.db.begin().await?;
    let input = json!([op, x]);
    let key = h
        .get("idempotency-key")
        .map(|v| v.to_str().map_err(|_| BAD))
        .transpose()?;
    if let Some(k) = key {
        if k.is_empty() || k.len() > 128 {
            return Err(BAD);
        }
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
            .bind(k)
            .execute(&mut *c)
            .await?;
        if let Some((a, b)) = sqlx::query_as::<_, (V, V)>(
            "SELECT input,output FROM requests WHERE actor=$1 AND key=$2",
        )
        .bind(&u.email)
        .bind(k)
        .fetch_optional(&mut *c)
        .await?
        {
            if a != input {
                return Err(CONFLICT);
            }
            for item in b.as_array().map_or(std::slice::from_ref(&b), Vec::as_slice) {
                event(&mut c, &u, item["id"].as_i64().ok_or(BAD)?).await?;
            }
            return Ok(Json(b));
        }
    }
    let output = if op == "postponeEvents" {
        let items = x
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 500)
            .ok_or(BAD)?;
        let mut result = Vec::new();
        for item in items {
            result.push(update(&mut c, &u, op, item).await?);
        }
        V::Array(result)
    } else {
        update(&mut c, &u, op, &x).await?
    };
    if let Some(k) = key {
        sqlx::query("INSERT INTO requests VALUES($1,$2,$3,$4)")
            .bind(&u.email)
            .bind(k)
            .bind(input)
            .bind(&output)
            .execute(&mut *c)
            .await?;
    }
    c.commit().await?;
    Ok(Json(output))
}

#[derive(Deserialize)]
pub struct Application {
    service: i64,
    day: Day,
    name: String,
}
pub async fn application(
    State(s): State<App>,
    Extension(u): Extension<User>,
    Json(x): Json<Application>,
) -> Web<Json<V>> {
    let mut c = s.db.begin().await?;
    access(&mut c, &u, x.service).await?;
    let ids:Vec<i64>=sqlx::query_scalar("UPDATE events SET due=now(),manual=false,version=version+1 WHERE service=$1 AND day=$2 AND application_event=$3 AND manual AND NOT locked AND status='AWAITING_TRIGGER' RETURNING id").bind(x.service).bind(x.day).bind(x.name).fetch_all(&mut *c).await?;
    audit(&mut c, &u, "application", x.service, json!(ids)).await?;
    c.commit().await?;
    Ok(Json(json!(ids)))
}
#[derive(Deserialize)]
pub struct Links {
    version: i64,
    dependencies: Vec<i64>,
}
pub async fn links(
    State(s): State<App>,
    Extension(u): Extension<User>,
    Path(id): Path<i64>,
    Json(x): Json<Links>,
) -> Web<Json<V>> {
    if x.dependencies.len() > 256 {
        return Err(BAD);
    }
    let mut c = s.db.begin().await?;
    let service = sqlx::query_scalar("SELECT service FROM events WHERE id=$1")
        .bind(id)
        .fetch_one(&mut *c)
        .await?;
    access(&mut c, &u, service).await?;
    let n=sqlx::query("UPDATE events SET version=version+1 WHERE id=$1 AND version=$2 AND status IN ('AWAITING_TRIGGER','PENDING_DEPENDENCIES') AND NOT locked").bind(id).bind(x.version).execute(&mut *c).await?;
    if n.rows_affected() == 0 {
        return Err(CONFLICT);
    }
    sqlx::query("DELETE FROM dependencies WHERE event=$1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    let n = sqlx::query(
        "INSERT INTO dependencies SELECT $1,id FROM events WHERE service=$2 AND id=ANY($3)",
    )
    .bind(id)
    .bind(service)
    .bind(&x.dependencies)
    .execute(&mut *c)
    .await?;
    if n.rows_affected() != x.dependencies.len() as u64 {
        return Err(BAD);
    }
    let cycle:bool=sqlx::query_scalar("WITH RECURSIVE chain(v) AS (SELECT prerequisite FROM dependencies WHERE event=$1 UNION SELECT d.prerequisite FROM dependencies d JOIN chain c ON d.event=c.v) SELECT EXISTS(SELECT FROM chain WHERE v=$1)").bind(id).fetch_one(&mut *c).await?;
    if cycle {
        return Err(CONFLICT);
    }
    audit(&mut c, &u, "dependencies", id, json!(x.dependencies)).await?;
    let value = event(&mut c, &u, id).await?;
    c.commit().await?;
    Ok(Json(value))
}

/// A timed-out remote operation may already have taken effect. Require an
/// approver and an external reconciliation reference before allowing a retry.
#[derive(Deserialize)]
pub struct Resolution {
    applied: bool,
    reference: String,
}
pub async fn reconcile(
    State(s): State<App>,
    Extension(user): Extension<User>,
    Path(key): Path<String>,
    Json(x): Json<Resolution>,
) -> Web<Json<V>> {
    if x.reference.trim().is_empty() || x.reference.len() > 256 {
        return Err(BAD);
    }
    let mut tx = s.db.begin().await?;
    let id:i64=sqlx::query_scalar("SELECT e.id FROM attempts a JOIN events e ON a.event=e.id JOIN services s ON e.service=s.id
 WHERE a.id=$1 AND e.status='FAILED' AND a.result='FAILED' AND a.response->>'reason'='timeout' AND a.response->>'reconcile'='true'
 AND (members IS NULL OR $2=ANY(members)) FOR UPDATE OF a,e").bind(&key).bind(user.id).fetch_one(&mut *tx).await?;
    let evidence =
        json!({"applied":x.applied,"reference":x.reference,"attempt":key,"reconcile":false});
    sqlx::query("UPDATE attempts SET response=response||$2 WHERE id=$1")
        .bind(key)
        .bind(&evidence)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE events SET status=CASE WHEN $2 THEN 'DONE' ELSE 'FAILED' END,version=version+1 WHERE id=$1").bind(id).bind(x.applied).execute(&mut *tx).await?;
    audit(&mut tx, &user, "reconcile", id, evidence).await?;
    let value = event(&mut tx, &user, id).await?;
    tx.commit().await?;
    Ok(Json(value))
}
