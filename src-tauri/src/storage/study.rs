use super::{settings::transaction, validation};
use crate::{
    error::AppError,
    scheduler::{study_day, study_options, StudyOption},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn stale() -> AppError {
    AppError::new("STUDY_CONFLICT", "学习状态已改变，请重新取卡")
}

/// @description 重启后旧窗口不能再持有活动会话或评分令牌。
/// @param conn 正式连接；now 启动时间。
/// @throws 数据库不可写。
pub(super) fn abandon_interrupted(conn: &Connection, now: i64) -> Result<(), AppError> {
    conn.execute(
        "UPDATE sessions SET status='abandoned',finished_at=?1 WHERE status='active'",
        [now],
    )?;
    Ok(())
}

/// @description 固定范围与日规则；相同范围的第二窗口复用会话。
/// @param timezone 系统 IANA 区域，用作首次默认值；library 单一启用词库或全部启用词库；now UTC 毫秒。
/// @throws 无效时区、归档词库或另一个范围已有活动会话。
pub(super) fn start(
    conn: &mut Connection,
    timezone: &str,
    library: Option<&str>,
    now: i64,
) -> Result<Value, AppError> {
    transaction(conn, |tx| {
        if let Some(key) = library {
            validation::id(key)?;
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM libraries WHERE id=? AND archived=0)",
                [key],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(AppError::validation("所选词库不存在或已归档"));
            }
        }
        if let Some((existing, scope)) = tx.query_row("SELECT id,json_extract(scope_json,'$.library_id') FROM sessions WHERE status='active'", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))).optional()? {
            if scope.as_deref() != library { return Err(AppError::new("STUDY_ACTIVE", "另一个范围已有活动会话，请先结束该会话")); }
            return Ok(json!(existing));
        }
        let (zone, hour): (String, i64) = tx.query_row("SELECT coalesce((SELECT json_extract(value_json,'$') FROM settings WHERE key='study_timezone'),?1),coalesce((SELECT json_extract(value_json,'$') FROM settings WHERE key='day_start_hour'),4)", [timezone], |r| Ok((r.get(0)?,r.get(1)?)))?;
        study_day(&zone, hour, now)?;
        tx.execute(
            "INSERT OR IGNORE INTO settings(key,value_json) VALUES('study_timezone',json_quote(?))",
            [&zone],
        )?;
        let session = id();
        tx.execute("INSERT INTO sessions(id,scope_json,started_at,status,timezone,day_start_hour) VALUES(?1,json_object('library_id',?2),?3,'active',?4,?5)", params![session,library,now,zone,hour])?;
        Ok(json!(session))
    })
}

struct Session {
    library: Option<String>,
    day: String,
    available: bool,
    card: Option<String>,
    revision: Option<i64>,
    token: Option<String>,
}

fn session(conn: &Connection, key: &str, now: i64) -> Result<Session, AppError> {
    let (zone,hour,library,card,revision,token) = conn.query_row("SELECT timezone,day_start_hour,json_extract(scope_json,'$.library_id'),json_extract(scope_json,'$.lease.card'),json_extract(scope_json,'$.lease.revision'),json_extract(scope_json,'$.lease.token') FROM sessions WHERE id=? AND status='active'", [key], |r| Ok((r.get::<_,String>(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?.ok_or_else(stale)?;
    let day = study_day(&zone, hour, now)?;
    let available = conn.query_row("SELECT count(DISTINCT card_id)<coalesce((SELECT json_extract(value_json,'$') FROM settings WHERE key='daily_new_limit'),20) FROM review_events WHERE study_day=? AND is_new_introduction=1 AND reverted_at IS NULL", [&day], |r| r.get(0))?;
    Ok(Session {
        library,
        day,
        available,
        card,
        revision,
        token,
    })
}

// EXISTS 避免共享词条重复入队；没有成员关系的词条不属于「全部启用词库」。
const IN_SCOPE: &str = "c.suspended=0 AND (c.buried_until IS NULL OR c.buried_until<=?1)
 AND EXISTS(SELECT 1 FROM library_words m JOIN libraries l ON l.id=m.library_id WHERE m.word_id=c.word_id AND l.archived=0 AND (?2 IS NULL OR l.id=?2))";
struct Card {
    id: String,
    revision: i64,
    state: String,
    step: Option<i64>,
    last: Option<i64>,
    stability: Option<f32>,
    difficulty: Option<f32>,
    retention: f32,
    text: Value,
}
impl Card {
    fn options(&self, now: i64) -> Result<Vec<StudyOption>, AppError> {
        study_options(
            &self.state,
            self.step,
            self.stability.zip(self.difficulty),
            self.last,
            now,
            self.retention,
        )
    }
}
fn candidate(
    conn: &Connection,
    s: &Session,
    now: i64,
    pinned: Option<&str>,
) -> Result<Option<Card>, AppError> {
    let sql = format!("SELECT c.id,c.revision,c.state,c.learning_step,c.last_review_at,c.stability,c.difficulty,p.desired_retention,w.kanji,w.kana,w.meaning,w.pitch,w.note,w.examples_jp,w.examples_cn
    FROM cards c JOIN words w ON w.id=c.word_id JOIN scheduler_parameters p ON p.id=c.parameter_set_id
    WHERE {IN_SCOPE} AND (?3 IS NULL OR c.id=?3) AND ((c.state!='new' AND c.due_at<=?1) OR (c.state='new' AND (?4 OR EXISTS(SELECT 1 FROM review_events e WHERE e.study_day=?5 AND e.card_id=c.id AND e.is_new_introduction=1 AND e.reverted_at IS NULL))))
    ORDER BY CASE c.state WHEN 'new' THEN 2 WHEN 'review' THEN 1 ELSE 0 END, CASE WHEN c.state='new' THEN c.eligible_since ELSE c.due_at END,c.id LIMIT 1");
    Ok(conn.query_row(&sql, params![now,s.library,pinned,s.available,s.day], |r| Ok(Card {
        id:r.get(0)?,revision:r.get(1)?,state:r.get(2)?,step:r.get(3)?,last:r.get(4)?,stability:r.get(5)?,difficulty:r.get(6)?,retention:r.get(7)?,
        text:json!({"kanji":r.get::<_,String>(8)?,"kana":r.get::<_,String>(9)?,"meaning":r.get::<_,String>(10)?,"pitch":r.get::<_,String>(11)?,"note":r.get::<_,String>(12)?,"examples_jp":r.get::<_,String>(13)?,"examples_cn":r.get::<_,String>(14)?}),
    })).optional()?)
}
fn clear_lease(conn: &Connection, session: &str) -> Result<(), AppError> {
    conn.execute("UPDATE sessions SET scope_json=json_remove(scope_json,'$.lease') WHERE id=? AND json_type(scope_json,'$.lease') IS NOT NULL", [session])?;
    Ok(())
}

/// @description 返回有效的已出示卡或按队列顺序派发一张新卡。
/// @param key 正式会话标识；now 后端时钟。
/// @throws 会话已结束、时钟倒退或数据库错误。
pub(super) fn next(conn: &mut Connection, key: &str, now: i64) -> Result<Value, AppError> {
    transaction(conn, |tx| {
        let s = session(tx, key, now)?;
        let pinned = match s.card.as_deref() {
            Some(card) => candidate(tx, &s, now, Some(card))?,
            None => None,
        };
        let card = match pinned {
            Some(c) => Some(c),
            None => candidate(tx, &s, now, None)?,
        };
        let Some(card) = card else {
            clear_lease(tx, key)?;
            let due:Option<i64>=tx.query_row(&format!("SELECT min(c.due_at) FROM cards c WHERE {IN_SCOPE} AND c.state IN ('learning','relearning') AND c.due_at>?1"),params![now,s.library],|r| r.get(0))?;
            return Ok(json!({"card":null,"next_due_at":due}));
        };
        let token = match s.token.filter(|_| {
            s.card.as_deref() == Some(card.id.as_str()) && s.revision == Some(card.revision)
        }) {
            Some(token) => token,
            None => {
                let new = id();
                tx.execute("UPDATE sessions SET scope_json=json_set(scope_json,'$.lease',json_object('card',?2,'revision',?3,'token',?4)) WHERE id=?1",params![key,card.id,card.revision,new])?;
                new
            }
        };
        let previews: Vec<_> = card
            .options(now)?
            .into_iter()
            .map(|p| json!({"rating":p.rating,"due_at_ms":p.due_at_ms}))
            .collect();
        let mut payload = card.text;
        payload["card_id"] = json!(card.id);
        payload["revision"] = json!(card.revision);
        payload["token"] = json!(token);
        payload["previews"] = json!(previews);
        Ok(json!({"card":payload,"next_due_at":null}))
    })
}

/// @description 不可变的评分意图；丢失响应时重发同一意图。
/// @param 不适用，数据类型。
/// @throws 不适用。
pub(super) struct Submission<'a> {
    pub session_id: &'a str,
    pub card_id: &'a str,
    pub revision: i64,
    pub token: &'a str,
    pub event_id: &'a str,
    pub rating: u8,
    pub elapsed_ms: i64,
}
fn snapshot(conn: &Connection, key: &str) -> Result<String, AppError> {
    Ok(conn.query_row("SELECT json_object('state',state,'due_at',due_at,'last_review_at',last_review_at,'stability',stability,'difficulty',difficulty,'reps',reps,'lapses',lapses,'learning_step',learning_step,'introduced_at',introduced_at,'revision',revision,'suspended',suspended,'buried_until',buried_until,'eligible_since',eligible_since,'scheduler_version',scheduler_version,'parameter_set_id',parameter_set_id) FROM cards WHERE id=?", [key], |r| r.get(0))?)
}

/// @description 在一个事务中消耗派卡令牌、更新卡片并记录完整评分事件。
/// @param intent 固定的客户端评分意图；now 后端评分时间。
/// @throws 未知卡片、令牌/版本冲突、无效评分或存储故障。
pub(super) fn rate(
    conn: &mut Connection,
    intent: Submission<'_>,
    now: i64,
) -> Result<Value, AppError> {
    let Submission {
        session_id,
        card_id,
        revision,
        token,
        event_id,
        rating,
        elapsed_ms,
    } = intent;
    validation::id(event_id)?;
    if !(1..=4).contains(&rating) || !(0..=120_000).contains(&elapsed_ms) {
        return Err(AppError::validation("评分或响应时间超出范围"));
    }
    transaction(conn, |tx| {
        let prior:Option<bool>=tx.query_row("SELECT coalesce(session_id=?2 AND card_id=?3 AND event_type='rating' AND rating=?4 AND elapsed_ms=?5 AND json_extract(before_json,'$.revision')=?6 AND json_extract(before_json,'$.token')=?7,0) FROM review_events WHERE id=?1",params![event_id,session_id,card_id,rating,elapsed_ms,revision,token],|r| r.get(0)).optional()?;
        if let Some(same) = prior {
            return if same {
                Ok(json!(event_id))
            } else {
                Err(stale())
            };
        }
        let s = session(tx, session_id, now)?;
        if s.card.as_deref() != Some(card_id)
            || s.token.as_deref() != Some(token)
            || s.revision != Some(revision)
        {
            return Err(stale());
        }
        let card = candidate(tx, &s, now, Some(card_id))?
            .filter(|c| c.revision == revision)
            .ok_or_else(stale)?;
        let options = card.options(now)?;
        let applied = &options[usize::from(rating - 1)];
        let before = snapshot(tx, card_id)?;
        tx.execute("UPDATE cards SET state=?2,due_at=?3,last_review_at=?4,stability=?5,difficulty=?6,learning_step=?7,reps=reps+1,lapses=lapses+?8,introduced_at=coalesce(introduced_at,?4),revision=revision+1 WHERE id=?1",params![card_id,applied.state,applied.due_at_ms,now,applied.stability,applied.difficulty,applied.step,applied.lapse])?;
        tx.execute("INSERT INTO review_events(id,card_id,session_id,event_type,rating,reviewed_at,study_day,elapsed_ms,before_json,after_json,scheduler_version,parameter_set_id,is_new_introduction) SELECT ?1,id,?2,'rating',?3,?4,?5,?6,json_set(?7,'$.token',?8),?9,scheduler_version,parameter_set_id,?10 FROM cards WHERE id=?11", params![event_id,session_id,rating,now,s.day,elapsed_ms,before,token,snapshot(tx,card_id)?,card.state=="new",card_id])?;
        clear_lease(tx, session_id)?;
        Ok(json!(event_id))
    })
}

/// @description 结束本次学习；已提交的评分不回滚。
/// @param key 会话标识；now 结束时间。
/// @throws 数据库错误。
pub(super) fn end(conn: &mut Connection, key: &str, now: i64) -> Result<Value, AppError> {
    conn.execute("UPDATE sessions SET status='completed',finished_at=?2,scope_json=json_remove(scope_json,'$.lease') WHERE id=?1 AND status='active'",params![key,now])?;
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::migrations;

    const NOW: i64 = 1_793_404_800_000;
    fn fixture() -> (tempfile::TempDir, Connection, String) {
        let dir = tempfile::tempdir().unwrap();
        let conn = migrations::open_database(&dir.path().join("study.db")).unwrap();
        let lib = id();
        conn.execute(
            "INSERT INTO libraries(id,name,created_at,updated_at) VALUES(?,'日语',0,0)",
            [&lib],
        )
        .unwrap();
        conn.execute_batch("INSERT INTO words(id,kanji,kana,meaning,created_at,updated_at) VALUES('one','一','いち','一',1,1),('two','二','に','二',2,2);
          INSERT INTO cards(id,word_id,card_type,state,scheduler_version,parameter_set_id,eligible_since) SELECT id,id,'recognition','new','6.6.2','fsrs6-default',created_at FROM words;
          INSERT INTO library_words SELECT l.id,w.id,0 FROM libraries l CROSS JOIN words w;
          INSERT INTO settings(key,value_json) VALUES('daily_new_limit','1');").unwrap();
        (dir, conn, lib)
    }
    fn submit<'a>(session: &'a str, card: &'a Value, event: &'a str) -> Submission<'a> {
        Submission {
            session_id: session,
            card_id: card["card_id"].as_str().unwrap(),
            revision: card["revision"].as_i64().unwrap(),
            token: card["token"].as_str().unwrap(),
            event_id: event,
            rating: 1,
            elapsed_ms: 9,
        }
    }
    #[test]
    fn lease_quota_replay_rollback_and_reopen() {
        let (dir, mut conn, lib) = fixture();
        let key = start(&mut conn, "Asia/Shanghai", Some(&lib), NOW).unwrap();
        let key = key.as_str().unwrap();
        assert_eq!(
            start(&mut conn, "UTC", Some(&lib), NOW).unwrap(),
            json!(key)
        );
        assert!(start(&mut conn, "UTC", None, NOW).is_err());
        let card = next(&mut conn, key, NOW).unwrap()["card"].clone();
        assert_eq!(card["card_id"], "one");
        assert_eq!(card, next(&mut conn, key, NOW).unwrap()["card"]);
        let event = id();
        conn.execute_batch("CREATE TEMP TRIGGER fail_event BEFORE INSERT ON review_events BEGIN SELECT RAISE(ABORT,'failed'); END;").unwrap();
        assert!(rate(&mut conn, submit(key, &card, &event), NOW).is_err());
        assert_eq!(card, next(&mut conn, key, NOW).unwrap()["card"]);
        conn.execute_batch("DROP TRIGGER fail_event").unwrap();
        assert_eq!(
            rate(&mut conn, submit(key, &card, &event), NOW).unwrap(),
            json!(event)
        );
        assert_eq!(
            rate(&mut conn, submit(key, &card, &event), NOW + 1).unwrap(),
            json!(event)
        );
        assert!(rate(&mut conn, submit(key, &card, &id()), NOW + 1).is_err());
        let mut altered = submit(key, &card, &event);
        altered.rating = 4;
        assert!(rate(&mut conn, altered, NOW + 1).is_err());
        assert_eq!(
            next(&mut conn, key, NOW).unwrap(),
            json!({"card":null,"next_due_at":NOW+60_000})
        );
        drop(conn);
        let mut conn = migrations::open_database(&dir.path().join("study.db")).unwrap();
        abandon_interrupted(&conn, NOW + 60_000).unwrap();
        assert!(next(&mut conn, key, NOW + 60_000).is_err());
        assert_eq!(
            rate(&mut conn, submit(key, &card, &event), NOW + 60_000).unwrap(),
            json!(event)
        );
        let key = start(&mut conn, "UTC", None, NOW + 60_000).unwrap();
        let due = next(&mut conn, key.as_str().unwrap(), NOW + 60_000).unwrap();
        assert_eq!(due["card"]["card_id"], "one");
        assert_eq!(due["card"]["revision"], 2);
        let (events,zone):(i64,String)=conn.query_row("SELECT (SELECT count(*) FROM review_events),timezone FROM sessions WHERE status='active'",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!((events, zone), (1, "Asia/Shanghai".into()));
    }
    #[test]
    fn score_revalidates_membership_and_paused_cards() {
        let (_dir, mut conn, lib) = fixture();
        let key = start(&mut conn, "UTC", Some(&lib), NOW).unwrap();
        let key = key.as_str().unwrap();
        let card = next(&mut conn, key, NOW).unwrap()["card"].clone();
        conn.execute("DELETE FROM library_words WHERE word_id='one'", [])
            .unwrap();
        assert!(rate(&mut conn, submit(key, &card, &id()), NOW).is_err());
        let next_card = next(&mut conn, key, NOW).unwrap()["card"].clone();
        assert_eq!(next_card["card_id"], "two");
        conn.execute("UPDATE cards SET suspended=1 WHERE id='two'", [])
            .unwrap();
        assert!(rate(&mut conn, submit(key, &next_card, &id()), NOW).is_err());
        assert!(next(&mut conn, key, NOW).unwrap()["card"].is_null());
        end(&mut conn, key, NOW).unwrap();
        assert!(next(&mut conn, key, NOW).is_err());
    }
}
