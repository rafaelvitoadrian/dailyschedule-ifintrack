use super::*;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Load {
    service: i64,
    name: String,
    members: Option<Vec<i64>>,
    operating_day: Option<Day>,
    #[serde(default)]
    auto_generate: bool,
    #[serde(default)]
    calendar: calendar::Holidays,
    #[serde(default)]
    actions: Vec<Action>,
    definitions: Vec<calendar::Definition>,
    #[serde(default)]
    generate: Vec<Day>,
    #[serde(default)]
    events: Vec<Historical>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Action {
    trigger_name: Option<String>,
    #[serde(default)]
    non_transactional: bool,
    id: i64,
    bean: String,
    name: String,
    timeout: i32,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Historical {
    id: i64,
    definition: i64,
    day: Day,
    scheduled_time: DateTime<Utc>,
    execution_time: Option<DateTime<Utc>>,
    status: String,
    #[serde(default)]
    dependencies: Vec<i64>,
    #[serde(default)]
    manual: bool,
    repeat_of: Option<i64>,
}
fn demo(day: Day) -> V {
    let defs = [
        ("Log iFinTrack", 1, vec![]),
        ("After log", 3, vec![101]),
        ("Error demo", 2, vec![]),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, action, depends))| {
        json!({"id":101+i,"service":7,"action":action,"name":name,"depends":depends,
 "rule":{"start":day,"time":"09:00:00","frequency":"DAILY","manual":true}})
    })
    .collect::<Vec<_>>();
    json!({"service":7,"name":"iFinTrack demo","definitions":defs,"generate":[day]})
}
pub async fn load(db: &PgPool, tz: Tz, mode: &str) -> Result<()> {
    let raw = if mode == "demo" {
        demo(Utc::now().with_timezone(&tz).date_naive())
    } else {
        serde_json::from_reader(std::io::stdin())?
    };
    let x: Load = serde_json::from_value(raw)?;
    let mut tx = db.begin().await?;
    let c = &mut *tx;
    let id = x.service;
    sqlx::query("LOCK TABLE events IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *c)
        .await?;
    sqlx::query("SET CONSTRAINTS ALL DEFERRED")
        .execute(&mut *c)
        .await?;
    let n=sqlx::query("INSERT INTO services(id,name,members,operating_day,auto_generate) VALUES($1,$2,$3,$4,$5) ON CONFLICT(id) DO UPDATE SET name=$2 WHERE services.name=$2 AND services.members IS NOT DISTINCT FROM $3 AND services.operating_day IS NOT DISTINCT FROM $4 AND services.auto_generate=$5").bind(id).bind(x.name).bind(x.members).bind(x.operating_day).bind(x.auto_generate).execute(&mut *c).await?;
    anyhow::ensure!(n.rows_affected() == 1, "service conflict {id}");
    for (d, b) in x.calendar {
        let n=sqlx::query("INSERT INTO calendar VALUES($1,$2,$3) ON CONFLICT(service,day) DO UPDATE SET business=$3 WHERE calendar.business=$3").bind(id).bind(d).bind(b).execute(&mut *c).await?;
        anyhow::ensure!(n.rows_affected() == 1, "calendar conflict {d}")
    }
    for a in x.actions {
        let n=sqlx::query("INSERT INTO actions(id,bean,name,timeout,trigger_name,non_transactional) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(id) DO UPDATE SET bean=$2 WHERE actions.bean=$2 AND actions.name=$3 AND actions.timeout=$4 AND actions.trigger_name IS NOT DISTINCT FROM $5 AND actions.non_transactional=$6").bind(a.id).bind(a.bean).bind(a.name).bind(a.timeout).bind(a.trigger_name).bind(a.non_transactional).execute(&mut *c).await?;
        anyhow::ensure!(n.rows_affected() == 1, "action conflict {}", a.id)
    }
    for def in &x.definitions {
        anyhow::ensure!(def.service == id, "service mismatch");
        let conflict:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM definitions WHERE id=$1 AND (action<>$2 OR name<>$3 OR rule<>$4 OR depends<>$5 OR parameters<>$6 OR NOT enabled))").bind(def.id).bind(def.action).bind(&def.name).bind(json!(def.rule)).bind(&def.depends).bind(json!(def.parameters)).fetch_one(&mut *c).await?;
        anyhow::ensure!(!conflict, "definition conflict {}", def.id);
        calendar::save(c, def)
            .await
            .map_err(|e| anyhow::anyhow!("definition {}: {e:?}", def.id))?;
    }
    calendar::validate(c, id)
        .await
        .map_err(|e| anyhow::anyhow!("dependency graph {e:?}"))?;
    let mut inserted = 0;
    for e in &x.events {
        anyhow::ensure!(
            e.id > 0 && e.status != "IN_PROGRESS",
            "reconcile active or invalid event {}",
            e.id
        );
        sqlx::query("INSERT INTO instances VALUES($1,$2,'CREATED') ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(e.day)
            .execute(&mut *c)
            .await?;
        let n=sqlx::query("INSERT INTO events(id,definition,service,day,name,action,parameters,due,executed,status,manual,repeat_of) SELECT $1,d.id,d.service,$2,name,action,parameters,$3,$4,$5,$6,$7 FROM definitions d WHERE d.id=$8 AND d.service=$9 ON CONFLICT(id) DO NOTHING")
 .bind(e.id).bind(e.day).bind(e.scheduled_time).bind(e.execution_time).bind(&e.status).bind(e.manual).bind(e.repeat_of).bind(e.definition).bind(id).execute(&mut *c).await?;
        inserted += n.rows_affected();
        if n.rows_affected() == 0 {
            let same:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM events WHERE id=$1 AND service=$2 AND definition=$3 AND day=$4 AND due=$5 AND status=$6 AND executed IS NOT DISTINCT FROM $7 AND manual=$8 AND repeat_of IS NOT DISTINCT FROM $9)").bind(e.id).bind(id).bind(e.definition).bind(e.day).bind(e.scheduled_time).bind(&e.status).bind(e.execution_time).bind(e.manual).bind(e.repeat_of).fetch_one(&mut *c).await?;
            anyhow::ensure!(same, "event conflict or missing definition {}", e.id);
        }
    }
    for e in &x.events {
        for dep in &e.dependencies {
            let n=sqlx::query("INSERT INTO dependencies SELECT $1,id FROM events WHERE id=$2 AND service=$3 ON CONFLICT(event,prerequisite) DO UPDATE SET prerequisite=excluded.prerequisite").bind(e.id).bind(dep).bind(id).execute(&mut *c).await?;
            anyhow::ensure!(n.rows_affected() == 1, "missing dependency {dep}");
        }
    }
    let cycle:bool=sqlx::query_scalar("WITH RECURSIVE paths(a,b) AS (SELECT event,prerequisite FROM dependencies UNION SELECT p.a,d.prerequisite FROM paths p JOIN dependencies d ON d.event=p.b) SELECT EXISTS(SELECT FROM paths WHERE a=b)").fetch_one(&mut *c).await?;
    anyhow::ensure!(!cycle, "cyclic dependency");
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *c)
        .await?;
    if inserted > 0 {
        let seq: i64 = sqlx::query_scalar(
            "SELECT greatest(max(id)+1,(SELECT last_value+1 FROM events_id_seq)) FROM events",
        )
        .fetch_one(&mut *c)
        .await?;
        sqlx::query(&format!(
            "ALTER TABLE events ALTER COLUMN id RESTART WITH {seq}"
        ))
        .execute(&mut *c)
        .await?;
    }
    let mut generated = 0;
    for day in x.generate {
        generated += calendar::generate(c, tz, id, day, "generate")
            .await
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    }
    let summary = json!({"mode":mode,"service":id,"definitions":x.definitions.len(),"imported":inserted,"generated":generated});
    audit(c, &system(), "import", id, summary.clone())
        .await
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    if mode == "dry-run" {
        tx.rollback().await?
    } else {
        tx.commit().await?
    }
    println!("{summary}");
    Ok(())
}
