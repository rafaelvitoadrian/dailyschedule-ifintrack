//! Map NamedAction.java and DailyScheduleJob's two request formats.
//! The action code identifies the original contract. It never authorizes an effect.
use super::*;

// Stable order. Append only, as embedded catalog IDs are assigned by position.
pub const CATALOG: [(&str, &str); 42] = [
    ("StartOfDay", "START_OF_DAY"),
    ("AddSettlementEngineRules", "ADD_SETTLEMENT_ENGINE_RULES"),
    (
        "RemoveSettlementEngineRules",
        "REMOVE_SETTLEMENT_ENGINE_RULES",
    ),
    ("RunSettlementBatch", "RUN_SETTLEMENT_BATCH"),
    (
        "CancelUnmatchedSettlementInstructions",
        "CANCEL_UNMATCHED_SETTLEMENT_INSTRUCTIONS",
    ),
    ("DownTime", "DOWN_TIME"),
    ("Realignment", "REALIGNMENT_ACTION"),
    ("LateExternalReconciliation", "LATE_EXTERNAL_RECONCILIATION"),
    ("CalculateFee", "CALCULATE_FEE"),
    (
        "StartPeriodicSettlementProcessing",
        "START_PERIODIC_SETTLEMENT_PROCESSING",
    ),
    ("SendSubscriptions", "SEND_SUBSCRIPTIONS"),
    ("NMHAction", "NMH_ACTION"),
    ("StartPeriodicReporting", "START_PERIODIC_REPORTING"),
    ("DormantAccountReports", "DORMANT_ACCOUNT_REPORTS"),
    ("SendMonthlyInvoiceReports", "SEND_MONTHLY_INVOICE_REPORTS"),
    ("SendMonthlyReports", "SEND_MONTHLY_REPORTS"),
    ("SendDailyPriceReports", "SEND_DAILY_PRICE_REPORTS"),
    ("SendDailyReports", "SEND_DAILY_REPORTS"),
    (
        "SendDailyCorporateActionReports",
        "SEND_DAILY_CORPORATE_ACTION_REPORTS",
    ),
    ("Purge", "PURGE"),
    ("OverduePaymentsAction", "OVERDUE_PAYMENTS_ACTION"),
    (
        "CancelSubscriptionsOutSideRange",
        "CANCEL_SUBSCRIPTIONS_OUTSIDE_RANGE",
    ),
    (
        "InCompleteCorporateActionAction",
        "INCOMPLETE_CORPORATEACTION",
    ),
    (
        "UnConfirmedCorporateActionAction",
        "UNCONFIRMED_CORPORATEACTION",
    ),
    ("CaOnEffectiveDateAction", "CA_ON_EFFECTIVE_DATE"),
    (
        "ProgressCaEventStateTransitionsAction",
        "PROGRESS_CAEVENT_STATE_TRANSITIONS",
    ),
    ("GenerateCaEventsAction", "GENERATE_CAEVENTS"),
    (
        "ProgressCaEventsToExecutedStateAction",
        "PROGRESS_CAEVENTS_TO_EXECUTED_STATE",
    ),
    (
        "CalculateCaEntitlementsAndNotifyAction",
        "CALCULATE_CAENTITLEMENTS_AND_NOTIFY",
    ),
    (
        "GenerateCaSettlementInstructionsAction",
        "GENERATE_CASETTLEMENTINSTRUCTIONS",
    ),
    (
        "CalculateCaEligibleBalancesAndNotifyIntraDayAction",
        "CALCULATE_CAELIGIBLEBALANCES_AND_NOTIFY_INTRADAY",
    ),
    (
        "PreliminaryCorporateActionAction",
        "PRELIMINARY_CORPORATEACTION",
    ),
    ("CreateExerciseCaEventAction", "CREATE_EXERCISE_CA_EVENT"),
    (
        "UnprocessedCorporateAction",
        "UNPROCESSED_CORPORATE_ACTION_EVENT",
    ),
    (
        "RejectPendingElectionCancellationRequests",
        "REJECT_PENDING_ELECTION_CANCELLATION_REQUESTS",
    ),
    (
        "CalculateCaEligibleBalancesAndNotifyOverdueMeetingsAction",
        "CALCULATE_CAELIGIBLEBALANCES_AND_NOTIFY_OVERDUE_MEETINGS",
    ),
    (
        "CalculateCaEntitlementsAndNotifyOverdueEventAction",
        "CALCULATE_CAENTITLEMENTS_AND_NOTIFY_OVERDUE_EVENT",
    ),
    (
        "ProgressCaEventStateTransitionsOverdueEventAction",
        "PROGRESS_CAEVENT_STATE_TRANSITIONS_OVERDUE_EVENT",
    ),
    (
        "GenerateCaPreliminaryEntitlementNotificationsOverdueEventAction",
        "GENERATE_PRELIMINARY_ENTITLEMENT_NOTIFICATIONS_OVERDUE_EVENT",
    ),
    (
        "GenerateCaPreliminaryEntitlementNotificationsAction",
        "GENERATE_PRELIMINARY_ENTITLEMENT_NOTIFICATIONS",
    ),
    ("CaAllExecutedAction", "CA_ALL_EXECUTED"),
    ("RunCorporateActionSimulation", "RUN_SIMULATION_OF_CA"),
];
pub fn action_code(bean: &str) -> Option<&'static str> {
    CATALOG
        .iter()
        .find_map(|(name, code)| (*name == bean).then_some(*code))
}

pub fn needs_dispatch(bean: &str) -> bool {
    !matches!(
        bean,
        "GenerateDailySchedule" | "PublishDailySchedule" | "LogAction" | "ErrorAction" | "NoOp"
    )
}

pub async fn install_catalog(db: &PgPool) -> Result<()> {
    let beans: Vec<_> = CATALOG.iter().map(|(bean, _)| *bean).collect();
    let mut tx = db.begin().await?;
    sqlx::query("LOCK TABLE actions IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    // Existing installations may use Oracle IDs and custom labels. Keep them.
    let inserted = sqlx::query(
        "INSERT INTO actions(id,bean,name)
        SELECT 91000000+pos, name, name FROM unnest($1::text[]) WITH ORDINALITY AS src(name,pos)
        WHERE NOT EXISTS (SELECT FROM actions a WHERE a.bean=src.name)",
    )
    .bind(&beans)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM actions WHERE bean=ANY($1)")
        .bind(&beans)
        .fetch_one(&mut *tx)
        .await?;
    anyhow::ensure!(total == CATALOG.len() as i64, "incomplete external catalog");
    if inserted > 0 {
        sqlx::query(
            "INSERT INTO audit(actor,operation,subject,detail,request_id)
            VALUES ('scheduler','install_external_catalog',0,$1,$2)",
        )
        .bind(json!({"inserted":inserted,"total":total}))
        .bind(Uuid::new_v4().to_string())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    tracing::info!("Daily Schedule catalog verified: {total} external actions, {inserted} added");
    Ok(())
}

pub fn message(row: &PgRow, packet: &V, tz: Tz, operating: Day, key: &str) -> V {
    let local = |t: DateTime<Utc>| t.with_timezone(&tz).naive_local();
    let due = local(row.get("due"));
    let id: i64 = row.get("id");
    let name: &str = row.get("name");
    let bean: &str = row.get("bean");
    let day: Day = row.get("day");
    let unique = format!("{name}@{} for {day}", due.format("%Y-%m-%dT%H:%M:%S%.f"));
    let mut data = if let Some(target) = row
        .get::<Option<&str>, _>("trigger_name")
        .filter(|t| !t.is_empty())
    {
        json!({"type":"ScheduledEventTriggerMsg","trigger":target,"timestamp":local(row.get("executed")),
            "operatingDate":operating,"deadline":local(row.get("deadline")),"auditEventId":key})
    } else {
        // In the PostgreSQL calendar model each calendar is keyed by service.
        json!({"type":"EventExecutionTriggerMsg","calendarId":row.get::<i64,_>("service"),
            "beanName":bean,"name":name,"timeoutInSeconds":row.get::<i32,_>("timeout"),
            "isNonTransactional":packet["nonTransactional"],"scheduledTime":due,"day":day,
            "latestScheduledDay":packet["latestScheduledDay"],"parameters":packet["parameters"],
            "messageHeader":{"sender":1,"bmi":format!("scheduledevent-{id}")}})
    };
    data["scheduledEventId"] = json!(id);
    data["uniqueName"] = json!(unique);
    data["actionCode"] = json!(action_code(bean));
    data
}

#[test]
fn every_external_action_maps_to_the_java_name() {
    let reference: V = serde_json::from_str(include_str!("../tests/actions.json")).unwrap();
    let beans = reference.as_object().unwrap();
    assert_eq!(beans.len(), 42);
    for (bean, code) in beans {
        assert_eq!(action_code(bean), code.as_str());
    }
    assert!(action_code("unknown").is_none());
}
