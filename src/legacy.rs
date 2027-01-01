// Convert Java message field names at the boundary, keeping one internal representation.
use super::*;
fn id(v: &V) -> Web<i64> {
    v.as_i64().or_else(|| v["id"].as_i64()).ok_or(BAD)
}
pub fn decode(v: &V, default: Day) -> Web<calendar::Definition> {
    if !v["rule"].is_null() {
        return serde_json::from_value(v.clone()).map_err(|_| BAD);
    }
    let t = &v["eventTrigger"];
    let weekdays = [
        "MONDAY",
        "TUESDAY",
        "WEDNESDAY",
        "THURSDAY",
        "FRIDAY",
        "SATURDAY",
        "SUNDAY",
    ];
    let weekday = match t["dayOfWeek"].as_str() {
        Some(w) => Some(1 + weekdays.iter().position(|d| *d == w).ok_or(BAD)?),
        None => None,
    };
    let business = match t["calendarDayType"].as_str() {
        Some("BUSINESS_DAY") => Some(true),
        Some("NON_BUSINESS_DAY" | "HOLIDAY") => Some(false),
        None | Some("ALL") => None,
        _ => return Err(BAD),
    };
    let application = match t["type"].as_str() {
        Some("APPLICATION") => Some(
            t["applicationEvent"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or(BAD)?,
        ),
        Some("TIMED") | None => None,
        _ => return Err(BAD),
    };
    let start = if t["startDay"].is_null() {
        json!(default)
    } else {
        t["startDay"].clone()
    };
    let time = format!(
        "{:02}:{:02}:00",
        t["hour"].as_u64().unwrap_or(0),
        t["minute"].as_u64().unwrap_or(0)
    );
    let depends = v["dependsOnEvents"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| id(d.get("eventDependency").unwrap_or(d)))
        .collect::<Web<Vec<_>>>()?;
    let rule = json!({"start":start,"stop":t["stopDay"],"business":business,"weekday":weekday,
 "backward":t["matchingDirection"]=="BACKWARD","time":time,"previousDay":t["previousDay"]==true,
 "frequency":t["frequency"].as_str().unwrap_or("DAILY"),"applicationEvent":application,
 "timeout":v["timeout"].as_i64().filter(|x|*x!=0),"hidden":v["hidden"]==true});
    Ok(calendar::Definition {
        id: id(v)?,
        name: v["name"].as_str().ok_or(BAD)?.into(),
        service: id(&v["businessService"])?,
        action: id(&v["eventAction"])?,
        rule: serde_json::from_value(rule).map_err(|_| BAD)?,
        depends,
        parameters: v["actionParameters"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
    })
}
#[test]
fn converts_trigger() {
    let d=decode(&json!({"id":1,"name":"Settlement","businessService":{"id":5},"eventAction":8,
 "eventTrigger":{"hour":12,"minute":10,"type":"TIMED","frequency":"BI_WEEKLY","dayOfWeek":"WEDNESDAY"},
 "dependsOnEvents":[{"eventDependency":{"id":4}}]}),Day::default()).unwrap();
    assert_eq!(d.depends, [4]);
    assert_eq!(d.rule.time.to_string(), "12:10:00");
}
