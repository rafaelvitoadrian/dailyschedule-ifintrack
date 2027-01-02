use super::*;
use subtle::ConstantTimeEq;
const BLOCKED: &str = "EXISTS (SELECT FROM dependencies d JOIN events p ON p.id=d.prerequisite WHERE d.event=e.id AND p.status NOT IN ('DONE','DELETED'))";

pub async fn initialize(s: &App) -> Web<()> {
    rollover(s).await?;
    s.beat
        .store(Utc::now().timestamp(), std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
pub async fn run(s: App) {
    let mut next_check = tokio::time::Instant::now();
    loop {
        if tokio::time::Instant::now() >= next_check {
            if let Err(e) = rollover(&s).await {
                tracing::error!(?e, "calendar rollover failed")
            }
            next_check = tokio::time::Instant::now() + Wait::from_secs(30);
        }
        let delay = match step(&s).await {
            Ok(more) => {
                s.beat
                    .store(Utc::now().timestamp(), std::sync::atomic::Ordering::Relaxed);
                if more { 5 } else { 500 }
            }
            Err(e) => {
                tracing::error!(?e, "worker transaction rolled back");
                1500
            }
        };
        tokio::time::sleep(Wait::from_millis(delay)).await
    }
}
async fn step(s: &App) -> Web<bool> {
    let mut tx = s.db.begin().await?;
    let c = &mut *tx;
    let user = system();
    if let Some((id,key))=sqlx::query_as::<_,(i64,String)>("SELECT e.id,a.id FROM events e JOIN attempts a ON e.id=a.event WHERE e.status='IN_PROGRESS' AND e.deadline<=now() AND a.finished IS NULL ORDER BY deadline LIMIT 1 FOR UPDATE OF e,a SKIP LOCKED").fetch_optional(&mut *c).await?{
 finish(c,&user,id,&key,false,json!({"reason":"timeout","reconcile":true})).await?;
 tx.commit().await?;return Ok(true)
 }
    let query = format!(
        "SELECT e.id, NOT e.forced AND {BLOCKED} AS blocked FROM events e WHERE e.status IN ('AWAITING_TRIGGER','PENDING_DEPENDENCIES') AND NOT e.manual AND NOT e.locked AND e.due<=now() AND (e.status='AWAITING_TRIGGER' OR e.forced OR NOT {BLOCKED}) ORDER BY due,id LIMIT 1 FOR UPDATE OF e SKIP LOCKED"
    );
    let Some((id, blocked)) = sqlx::query_as::<_, (i64, bool)>(&query)
        .fetch_optional(&mut *c)
        .await?
    else {
        return Ok(false);
    };
    if blocked {
        sqlx::query(
            "UPDATE events SET status='PENDING_DEPENDENCIES',version=version+1 WHERE id=$1",
        )
        .bind(id)
        .execute(&mut *c)
        .await?;
        audit(c, &user, "waiting", id, json!({})).await?;
    } else {
        let key = Uuid::new_v4().to_string();
        sqlx::query("UPDATE events e SET status='IN_PROGRESS',executed=now(),deadline=now()+coalesce(e.custom_timeout,a.timeout)*interval '1 second',locked=true,version=version+1 FROM actions a WHERE e.id=$1 AND e.action=a.id").bind(id).execute(&mut *c).await?;
        let row = sqlx::query("SELECT * FROM details WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *c)
            .await?;
        let bean: &str = row.get("bean");
        let day: Day = row.get("day");
        let service: i64 = row.get("service");
        sqlx::query("INSERT INTO attempts(id,event) VALUES($1,$2)")
            .bind(&key)
            .bind(id)
            .execute(&mut *c)
            .await?;
        audit(
            c,
            &user,
            "start",
            id,
            json!({"attempt":key,"action":bean,"forced":row.get::<bool,_>("forced")}),
        )
        .await?;
        let outcome = match bean {
            "LogAction" => {
                sqlx::query("INSERT INTO log_effects VALUES($1,$2)")
                    .bind(&key)
                    .bind(row.get::<&str, _>("name"))
                    .execute(&mut *c)
                    .await?;
                Some(true)
            }
            "ErrorAction" => Some(false),
            "NoOp" => Some(true),
            "GenerateDailySchedule" | "PublishDailySchedule" => {
                use sqlx::Acquire;
                let mut sp = c.begin().await?;
                let r = local_schedule(&mut sp, s.tz, service, day, bean).await;
                match r {
                    Ok(()) => {
                        sp.commit().await?;
                        Some(true)
                    }
                    Err(e) => {
                        sp.rollback().await?;
                        tracing::error!(?e, id, "schedule operation failed");
                        Some(false)
                    }
                }
            }
            _ if s.worker.is_some() => {
                let mut packet = payload(&row);
                packet["attemptId"] = json!(key);
                packet["deadline"] = json!(row.get::<DateTime<Utc>, _>("deadline"));
                packet["latestScheduledDay"]=json!(sqlx::query_scalar::<_,Option<Day>>("SELECT max(day) FROM events WHERE definition=$1 AND day<$2 AND status<>'DELETED'").bind(row.get::<i64,_>("definition")).bind(day).fetch_one(&mut *c).await?);
                let today = Utc::now().with_timezone(&s.tz).date_naive();
                let operating: Day = sqlx::query_scalar(
                    "SELECT coalesce(operating_day,$2) FROM services WHERE id=$1",
                )
                .bind(service)
                .bind(today)
                .fetch_one(&mut *c)
                .await?;
                packet["triggerMessage"] = trigger::message(&row, &packet, s.tz, operating, &key);
                // Failed conversions roll back only the outbox work. A bad row
                // must not keep the queue locked on the same event forever.
                use sqlx::Acquire;
                let mut sp = c.begin().await?;
                let result = business::prepare(&mut sp, bean, &key, id, today, &mut packet).await;
                match result {
                    Err(e) => {
                        sp.rollback().await?;
                        tracing::error!(id, bean, ?e, "cannot prepare business action");
                        Some(false)
                    }
                    Ok(business::Delivery::Empty) => {
                        sp.commit().await?;
                        Some(true)
                    }
                    Ok(business::Delivery::Required) => {
                        sqlx::query("UPDATE attempts SET payload=$1 WHERE id=$2")
                            .bind(packet)
                            .bind(&key)
                            .execute(&mut *sp)
                            .await?;
                        sp.commit().await?;
                        None
                    }
                }
            }
            _ => {
                tracing::error!(id, bean, "external dispatcher disabled");
                Some(false)
            }
        };
        if let Some(ok) = outcome {
            finish(c, &user, id, &key, ok, json!({"action":bean,"ok":ok})).await?
        }
    }
    tx.commit().await?;
    Ok(true)
}
async fn local_schedule(c: &mut Conn, tz: Tz, id: i64, day: Day, bean: &str) -> Web<()> {
    if bean == "PublishDailySchedule" {
        calendar::generate(c, tz, id, day, "publish").await?;
    } else {
        let last = calendar::next(&calendar::calendar(c, id).await?, day, 1, true)?;
        let mut d = day;
        while d < last {
            d = d.succ_opt().ok_or(BAD)?;
            calendar::generate(c, tz, id, d, "generate").await?;
        }
    }
    Ok(())
}
async fn finish(c: &mut Conn, user: &User, id: i64, key: &str, ok: bool, data: V) -> Web<()> {
    let state = if ok { "DONE" } else { "FAILED" };
    sqlx::query(
        "UPDATE attempts SET finished=now(),result=$1,response=$2 WHERE id=$3 AND finished IS NULL",
    )
    .bind(state)
    .bind(&data)
    .bind(key)
    .execute(&mut *c)
    .await?;
    sqlx::query(
        "UPDATE events SET status=$1,locked=false,deadline=NULL,version=version+1 WHERE id=$2",
    )
    .bind(state)
    .bind(id)
    .execute(&mut *c)
    .await?;
    audit(
        c,
        user,
        state,
        id,
        json!({"attempt":key,"timeout":data["reason"]=="timeout"}),
    )
    .await
}
pub(super) fn authorize(s: &App, h: &HeaderMap) -> Web<()> {
    let expected = s.worker.as_ref().ok_or(MISSING)?;
    let key = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(UNAUTH)?;
    if !bool::from(key.as_bytes().ct_eq(expected.as_bytes())) {
        return Err(UNAUTH);
    }
    Ok(())
}
pub async fn claim(State(s): State<App>, h: HeaderMap) -> Web<Json<Option<V>>> {
    authorize(&s, &h)?;
    // Each delivery must be deduplicated by attemptId by the consumer.
    let packet=sqlx::query_scalar("UPDATE attempts SET delivered=now() WHERE id=(SELECT a.id FROM attempts a JOIN events e ON e.id=a.event WHERE payload IS NOT NULL AND finished IS NULL AND e.deadline>now() AND (delivered IS NULL OR delivered<now()-interval '60 seconds') ORDER BY started LIMIT 1 FOR UPDATE OF a SKIP LOCKED) RETURNING payload").fetch_optional(&s.db).await?;
    Ok(Json(packet))
}
pub async fn result(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Json(data): Json<V>,
) -> Web<Code> {
    authorize(&s, &h)?;
    let ok = data["ok"].as_bool().ok_or(BAD)?;
    let mut c = s.db.begin().await?;
    let row=sqlx::query("SELECT e.id,a.response,a.payload,e.deadline>clock_timestamp() AS active FROM attempts a JOIN events e ON a.event=e.id WHERE a.id=$1 AND a.delivered IS NOT NULL FOR UPDATE OF e,a").bind(&key).fetch_one(&mut *c).await?;
    if let Some(old) = row.get::<Option<V>, _>("response") {
        return if old == data {
            Ok(Code::NO_CONTENT)
        } else {
            Err(CONFLICT)
        };
    }
    if row.get::<Option<bool>, _>("active") != Some(true) {
        return Err(CONFLICT);
    }
    business::validate_ack(&row.get::<V, _>("payload")["command"], &data)?;
    finish(&mut c, &system(), row.get("id"), &key, ok, data).await?;
    c.commit().await?;
    Ok(Code::NO_CONTENT)
}
async fn rollover(s: &App) -> Web<()> {
    let today = Utc::now().with_timezone(&s.tz).date_naive();
    let services:Vec<(i64,Day)>=sqlx::query_as("SELECT id,coalesce(operating_day,$1) FROM services WHERE auto_generate AND NOT EXISTS (SELECT FROM instances WHERE service=services.id AND day=coalesce(operating_day,$1))").bind(today).fetch_all(&s.db).await?;
    for (id, day) in services {
        let mut tx = s.db.begin().await?;
        let count = calendar::generate(&mut tx, s.tz, id, day, "generate").await?;
        audit(
            &mut tx,
            &system(),
            "rollover",
            id,
            json!({"day":day,"count":count}),
        )
        .await?;
        tx.commit().await?;
    }
    Ok(())
}
