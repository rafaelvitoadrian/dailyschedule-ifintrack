//! Port of akunkeuangan-service-v2 4acfdd5, service/eventaction and
//! SettlementInstructionPairCreateConverter. The transport is a JSON outbox.
use super::*;
pub enum Delivery {
    Empty,
    Required,
}

fn batch(id: i64) -> V {
    json!({"type":"CreateBatchNotificationMsg","scheduledEventId":id,
        "settleOneNodeIndividually":false,"bypassOptionalProcessInitiationChecks":false,
        "optimizationStepGroups":["BASIC"],"splitBatchIntoAdequateTransactions":false})
}

pub async fn prepare(
    c: &mut Conn,
    bean: &str,
    key: &str,
    id: i64,
    today: Day,
    packet: &mut V,
) -> Web<Delivery> {
    packet["command"] = match bean {
        "DownTime" => json!({"type":"OperatingDateMsg","operatingDate":today}),
        "RunSettlementBatch" => batch(id),
        "StartOfDay" => {
            // One statement, one snapshot. A conversion error fails the whole attempt.
            let count = sqlx::query("INSERT INTO settlement_pairs(attempt,transaction_id,account_id,reference,trade_day,settlement_day,volume)
                SELECT $1,t.id,t.id_akuntransaksi,t.internalreference,t.transaksi_date::date,$2,t.nominal
                FROM public.transaksikeuangan t WHERE t.archived_at IS NULL AND t.internalreference IS NOT NULL
                AND NOT EXISTS (SELECT 1 FROM public.csv_settlementinstruction_akunkeuangan s
                                WHERE s.instructionreference=t.internalreference)")
                .bind(key).bind(today).execute(c).await?.rows_affected();
            if count == 0 {
                return Ok(Delivery::Empty);
            }
            json!({"type":"SettlementInstructionPairCreateMsg","count":count,
                "path":format!("/internal/pairs/{key}")})
        }
        // The original DailySchedule forwards these actions to their owner.
        // Preserve the unchanged packet for legacy adapters.
        _ => return Ok(Delivery::Required),
    };
    Ok(Delivery::Required)
}

struct Pair {
    account: i64,
    reference: String,
    day: Day,
    trade: Day,
    volume: i64,
}
impl Pair {
    fn leg(&self, deliver: bool) -> V {
        let (account, counterpart, servicing, party, direction, movement) = if deliver {
            (1, self.account, 1, 52, "CREDIT", "DELIVER")
        } else {
            (self.account, 1, 52, 1, "DEBIT", "RECEIVE")
        };
        json!({
            "attributes":{
                "cashSubbalanceType":"AVAILABLE","cpfMethod":"NOTHING","identAccountServicing":servicing,
                "identCashAgent":0,"identCounterpart":party,"identCsdOfCounterparty":1,"identCurrency":0,
                "identInstructingParty":1,"identInstrument":55,"identPaymentSystem":0,
                "identSecuritiesAccount":account,"identSecuritiesAccountOfCounterparty":counterpart,
                "identSource":1,"identTradePriceCurrency":0,"identTransactionType":4,
                "instructionReference":self.reference,"instrumentName":"IDR","paymentDirection":direction,
                "securitiesMovement":movement,"securitiesSubbalanceType":"AVAILABLE",
                "settlementDate":self.day,"tradeDate":self.trade,"volume":self.volume
            },
            "details":{"interestRate":9,"tradeAmountCurrency":0},
            "settlementParameters":{"onHoldByCSD":false,"onHoldByCoSD":false,"onHoldByCsdValidation":false,
                "onHoldByParticipant":false,"onHoldBySystem":false,"poolCounter":0,
                "settlementMethod":"BATCH_SETTLEMENT","settlementPattern":"PATTERN_FOUR"},
            "status":{"matchingStatus":"UNMATCHED"}
        })
    }
}

#[derive(Deserialize)]
pub struct Cursor {
    after: Option<i64>,
}

pub async fn pairs(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Query(cursor): Query<Cursor>,
) -> Web<impl IntoResponse> {
    worker::authorize(&s, &h)?;
    let mut tx = s.db.begin().await?;
    sqlx::query(
        "SELECT a.id FROM attempts a JOIN events e ON e.id=a.event WHERE a.id=$1
        AND a.delivered IS NOT NULL AND a.finished IS NULL AND e.deadline>now()
        AND a.payload->'command'->>'type'='SettlementInstructionPairCreateMsg' FOR SHARE OF e,a",
    )
    .bind(&key)
    .fetch_one(&mut *tx)
    .await?;
    let rows=sqlx::query("SELECT transaction_id,account_id,reference,trade_day,settlement_day,volume::bigint AS volume
        FROM settlement_pairs WHERE attempt=$1 AND ($2::bigint IS NULL OR transaction_id>$2)
        ORDER BY transaction_id LIMIT 101").bind(&key).bind(cursor.after).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let next = (rows.len() > 100).then(|| rows[99].get::<i64, _>("transaction_id"));
    let items: Vec<_> = rows
        .iter()
        .take(100)
        .map(|r| {
            let id: i64 = r.get("transaction_id");
            let pair = Pair {
                account: r.get("account_id"),
                reference: r.get("reference"),
                day: r.get("settlement_day"),
                trade: r.get("trade_day"),
                volume: r.get("volume"),
            };
            json!({"messageId":format!("{key}/{id}"),"processingChannel":"SI_ROUTER",
            "firstLeg":pair.leg(true),"secondLeg":pair.leg(false)})
        })
        .collect();
    Ok((
        [("cache-control", "no-store")],
        Json(json!({"items":items,"next":next})),
    ))
}

pub fn validate_ack(command: &V, data: &V) -> Web<()> {
    if command["type"] == "SettlementInstructionPairCreateMsg"
        && data["ok"] == true
        && (command["count"].as_u64().is_none() || command["count"] != data["processed"])
    {
        return Err(CONFLICT);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settlement_contract() {
        let pair = Pair {
            account: 72,
            reference: "TK01".into(),
            day: "2026-12-11".parse().unwrap(),
            trade: "2026-12-09".parse().unwrap(),
            volume: 9007199254740993,
        };
        let a = pair.leg(true);
        let b = pair.leg(false);
        assert_eq!(a["attributes"]["volume"], 9007199254740993i64);
        assert_eq!(a["attributes"]["identSecuritiesAccount"], 1);
        assert_eq!(b["attributes"]["identSecuritiesAccount"], 72);
        assert_eq!(a["attributes"]["paymentDirection"], "CREDIT");
        assert_eq!(b["attributes"]["securitiesMovement"], "RECEIVE");
        assert_eq!(
            b["settlementParameters"]["settlementMethod"],
            "BATCH_SETTLEMENT"
        );
        assert_eq!(batch(992)["scheduledEventId"], 992);
        assert_eq!(batch(992)["optimizationStepGroups"], json!(["BASIC"]));
        let command = json!({"type":"SettlementInstructionPairCreateMsg","count":42});
        assert!(validate_ack(&command, &json!({"ok":true,"processed":41})).is_err());
        assert!(validate_ack(&command, &json!({"ok":true,"processed":42})).is_ok());
    }
}
