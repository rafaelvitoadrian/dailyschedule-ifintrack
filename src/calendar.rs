use super::*;
use chrono::{Datelike, Months, NaiveTime, TimeZone};
use std::collections::HashMap;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    pub start: Day,
    pub stop: Option<Day>,
    pub time: NaiveTime,
    frequency: Frequency,
    weekday: Option<u32>,
    business: Option<bool>,
    #[serde(default)]
    backward: bool,
    #[serde(default)]
    previous_day: bool,
    #[serde(default)]
    pub manual: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application_event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout: Option<i32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    hidden: bool,
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Frequency {
    Once,
    Daily,
    Weekly,
    BiWeekly,
    Monthly,
    Quarterly,
    Yearly,
}
pub type Holidays = HashMap<Day, bool>;
fn business(days: &Holidays, d: Day) -> bool {
    days.get(&d)
        .copied()
        .unwrap_or(d.weekday().number_from_monday() <= 5)
}
fn move_day(d: Day, n: i64) -> Web<Day> {
    d.checked_add_signed(Duration::days(n)).ok_or(BAD)
}
pub async fn calendar(c: &mut Conn, id: i64) -> Web<Holidays> {
    Ok(
        sqlx::query_as("SELECT day,business FROM calendar WHERE service=$1")
            .bind(id)
            .fetch_all(c)
            .await?
            .into_iter()
            .collect(),
    )
}
pub fn next(days: &Holidays, day: Day, dir: i64, kind: bool) -> Web<Day> {
    for n in 1..=366 {
        let d = move_day(day, n * dir)?;
        if business(days, d) == kind {
            return Ok(d);
        }
    }
    Err(BAD)
}
impl Rule {
    pub fn validate(&self) -> Web<()> {
        if self.timeout.is_some_and(|v| !(1..=86400).contains(&v))
            || self
                .application_event
                .as_ref()
                .is_some_and(|v| v.trim().is_empty())
            || !(1900..=9998).contains(&self.start.year())
            || self.stop.is_some_and(|d| d < self.start)
            || self.weekday.is_some_and(|w| !(1..=7).contains(&w))
        {
            Err(BAD)
        } else {
            Ok(())
        }
    }
    // Anchor every monthly increment to the original date, including leap days.
    fn hit(&self, d: Day) -> bool {
        if d < self.start {
            return false;
        }
        let n = (d - self.start).num_days();
        let months =
            (d.year() - self.start.year()) * 12 + d.month() as i32 - self.start.month() as i32;
        use Frequency::*;
        let period = match self.frequency {
            Once => return n == 0,
            Daily => return true,
            Weekly => return n % 7 == 0,
            BiWeekly => return n % 14 == 0,
            Monthly => 1,
            Quarterly => 3,
            Yearly => 12,
        };
        months % period == 0 && self.start.checked_add_months(Months::new(months as u32)) == Some(d)
    }
    fn matches(&self, d: Day, days: &Holidays) -> Web<bool> {
        if d < self.start
            || self.stop.is_some_and(|stop| d > stop)
            || self.business.is_some_and(|b| business(days, d) != b)
        {
            return Ok(false);
        }
        let dir = if self.backward { 1 } else { -1 };
        // Walk back from the candidate to its unadjusted recurrence.
        for offset in 0..=366 {
            let nominal = move_day(d, dir * offset)?;
            if offset > 0 && self.business.is_none_or(|b| b == business(days, nominal)) {
                break;
            }
            if nominal == self.start {
                return Ok(true);
            }
            if let Some(w) = self.weekday {
                if nominal.weekday().number_from_monday() != w {
                    continue;
                }
                for k in 0..7 {
                    let base = move_day(nominal, k * dir)?;
                    if base > self.start && self.hit(base) {
                        return Ok(true);
                    }
                }
            } else if self.hit(nominal) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn next_run(&self, from: Day, days: &Holidays) -> Web<Day> {
        let first = from.max(self.start);
        for i in 0..3661 {
            let day = move_day(first, i)?;
            if self.matches(day, days)? {
                return Ok(day);
            }
        }
        Err(MISSING)
    }
    fn clock(&self) -> (bool, NaiveTime) {
        (!self.previous_day, self.time)
    }
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    pub id: i64,
    pub service: i64,
    pub action: i64,
    pub name: String,
    pub rule: Rule,
    #[serde(default)]
    pub depends: Vec<i64>,
    #[serde(default)]
    pub parameters: Vec<V>,
}
pub async fn save(c: &mut Conn, x: &Definition) -> Web<()> {
    x.rule.validate()?;
    if x.name.trim().is_empty() || x.id <= 0 || x.depends.len() > 256 {
        return Err(BAD);
    }
    let n=sqlx::query("INSERT INTO definitions(id,service,action,name,rule,depends,parameters) VALUES($1,$2,$3,$4,$5,$6,$7)
 ON CONFLICT(id) DO UPDATE SET action=$3,name=$4,rule=$5,depends=$6,parameters=$7,enabled=true WHERE definitions.service=$2")
 .bind(x.id).bind(x.service).bind(x.action).bind(&x.name).bind(json!(x.rule)).bind(&x.depends).bind(json!(x.parameters)).execute(c).await?;
    if n.rows_affected() != 1 {
        return Err(CONFLICT);
    }
    Ok(())
}
pub async fn validate(c: &mut Conn, id: i64) -> Web<()> {
    let rows: Vec<(i64, Vec<i64>)> =
        sqlx::query_as("SELECT id,depends FROM definitions WHERE service=$1 AND enabled")
            .bind(id)
            .fetch_all(c)
            .await?;
    let mut edges = HashMap::<i64, Vec<i64>>::new();
    let mut counts = HashMap::new();
    for (event, deps) in rows {
        counts.insert(event, deps.len());
        for d in deps {
            edges.entry(d).or_default().push(event);
        }
    }
    let mut free: Vec<_> = counts
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(id, _)| *id)
        .collect();
    while let Some(e) = free.pop() {
        counts.remove(&e);
        for v in edges.remove(&e).unwrap_or_default() {
            let count = counts.get_mut(&v).ok_or(BAD)?;
            *count -= 1;
            if *count == 0 {
                free.push(v)
            }
        }
    }
    if !counts.is_empty() {
        return Err(Error(
            Code::CONFLICT,
            "Dependency cycle or missing definition",
        ));
    }
    Ok(())
}
pub async fn generate(c: &mut Conn, tz: Tz, id: i64, day: Day, op: &str) -> Web<u64> {
    if !(1900..=9998).contains(&day.year()) {
        return Err(BAD);
    }
    sqlx::query("SELECT id FROM services WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut *c)
        .await?;
    if op == "delete" || op == "regenerate" {
        let statuses: Vec<String> =
            sqlx::query_scalar("SELECT status FROM events WHERE service=$1 AND day=$2 FOR UPDATE")
                .bind(id)
                .bind(day)
                .fetch_all(&mut *c)
                .await?;
        if statuses
            .iter()
            .any(|x| matches!(x.as_str(), "IN_PROGRESS" | "DONE" | "FAILED"))
        {
            return Err(CONFLICT);
        }
        let n=sqlx::query("UPDATE events SET status='DELETED', version=version+1 WHERE service=$1 AND day=$2 AND status<>'DELETED'").bind(id).bind(day).execute(&mut *c).await?;
        sqlx::query("UPDATE instances SET status='DELETED' WHERE service=$1 AND day=$2")
            .bind(id)
            .bind(day)
            .execute(&mut *c)
            .await?;
        if op == "delete" {
            return Ok(n.rows_affected());
        }
    }
    if op == "publish" {
        let n=sqlx::query("UPDATE instances SET status='PUBLISHED' WHERE service=$1 AND day=$2 AND status<>'DELETED'").bind(id).bind(day).execute(c).await?;
        return if n.rows_affected() == 1 {
            Ok(1)
        } else {
            Err(MISSING)
        };
    }
    if !matches!(op, "generate" | "regenerate") {
        return Err(BAD);
    }
    let n=sqlx::query("INSERT INTO instances(service,day,status) VALUES($1,$2,'CREATED') ON CONFLICT(service,day) DO UPDATE SET status='CREATED' WHERE instances.status='DELETED'").bind(id).bind(day).execute(&mut *c).await?;
    if n.rows_affected() == 0 {
        return Ok(0);
    }
    let days = calendar(c, id).await?;
    let rows=sqlx::query("SELECT d.id,d.rule,a.bean FROM definitions d JOIN actions a ON d.action=a.id WHERE d.service=$1 AND enabled ORDER BY d.id").bind(id).fetch_all(&mut *c).await?;
    let mut active = vec![];
    let mut down = None;
    let mut start = None;
    for row in rows {
        let r: Rule = serde_json::from_value(row.get("rule")).map_err(|_| BAD)?;
        if !r.matches(day, &days)? {
            continue;
        }
        match row.get::<&str, _>("bean") {
            "DownTime" => down = Some(r.clock()),
            "StartOfDay" => start = Some(r.clock()),
            _ => {}
        }
        active.push((row.get::<i64, _>("id"), r));
    }
    for (def, r) in &active {
        let kind = business(&days, day);
        let mut date = move_day(day, -i64::from(r.previous_day))?;
        if down.is_some_and(|t| r.clock() <= t) {
            date = move_day(date, 1 - (day - next(&days, day, -1, kind)?).num_days())?
        } else if down.is_none() && start.is_some_and(|t| r.clock() < t) {
            date = move_day(date, (next(&days, day, 1, kind)? - day).num_days())?
        }
        let due = tz
            .from_local_datetime(&date.and_time(r.time))
            .earliest()
            .ok_or(Error(Code::BAD_REQUEST, "Nonexistent local time"))?
            .to_utc();
        sqlx::query("INSERT INTO events(definition,service,day,name,action,parameters,due,manual) SELECT id,service,$2,name,action,parameters,$3,$4 FROM definitions WHERE id=$1")
 .bind(def).bind(day).bind(due).bind(r.manual||r.application_event.is_some()).execute(&mut *c).await?;
    }
    sqlx::query("INSERT INTO dependencies SELECT e.id,p.id FROM events e JOIN definitions d ON e.definition=d.id JOIN events p ON p.definition=ANY(d.depends) AND p.day=e.day AND p.status<>'DELETED' AND p.repeat_of IS NULL WHERE e.service=$1 AND e.day=$2 AND e.status<>'DELETED'").bind(id).bind(day).execute(c).await?;
    Ok(active.len() as u64)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recurrence() {
        let mut r: Rule = serde_json::from_value(
            json!({"start":"2024-01-31","time":"10:00:00","frequency":"MONTHLY"}),
        )
        .unwrap();
        let mut days = Holidays::new();
        let day = |d: &str| d.parse::<Day>().unwrap();
        assert!(r.hit(day("2024-02-29")));
        assert!(r.hit(day("2024-03-31")));
        assert!(!r.hit(day("2024-03-29")));
        r.business = Some(true);
        days.insert(day("2024-04-01"), false);
        assert_eq!(
            r.next_run(day("2024-03-01"), &days).unwrap(),
            day("2024-04-02")
        );
        r.backward = true;
        assert_eq!(
            r.next_run(day("2024-03-01"), &days).unwrap(),
            day("2024-03-29")
        );
    }
}
