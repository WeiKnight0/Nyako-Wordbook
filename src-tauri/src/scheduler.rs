use crate::error::AppError;
use fsrs::{MemoryState, FSRS};
use serde::Serialize;

/// @description 四级反馈对应的初始记忆状态与到期时间。
/// @param 不适用，数据类型。
/// @throws 不适用。
#[derive(Debug, Serialize, PartialEq)]
pub struct RatingPreview {
    pub rating: u8,
    pub stability_days: f32,
    pub difficulty: f32,
    pub interval_days: f32,
    pub due_at_ms: i64,
}

/// @description 按固定保持率生成初次学习的四级反馈预览。
/// @param now_ms 当前时间戳，用于计算到期时间。
/// @throws 返回 FSRS 计算失败的业务错误。
pub(super) fn preview(now_ms: i64) -> Result<Vec<RatingPreview>, AppError> {
    let states = FSRS::default()
        .next_states(None, 0.9, 0)
        .map_err(|_| AppError::validation("FSRS 无法计算初始状态"))?;
    Ok([states.again, states.hard, states.good, states.easy]
        .into_iter()
        .enumerate()
        .map(|(i, state)| {
            let delay = match i {
                0 => 60_000,
                1 => 300_000,
                2 => 600_000,
                _ => (state.interval.clamp(1.0, 36500.0).round() as i64) * 86_400_000,
            };
            RatingPreview {
                rating: i as u8 + 1,
                stability_days: state.memory.stability,
                difficulty: state.memory.difficulty,
                interval_days: state.interval,
                due_at_ms: now_ms + delay,
            }
        })
        .collect())
}

/// @description 检查同日复习生成的记忆状态有效性。
/// @param 无。
/// @throws 返回 FSRS 计算失败的业务错误。
pub(super) fn verify_same_day() -> Result<bool, AppError> {
    let fsrs = FSRS::default();
    let current = MemoryState {
        stability: 2.3065,
        difficulty: 2.118104,
    };
    let next = fsrs
        .next_states(Some(current), 0.9, 0)
        .map_err(|_| AppError::validation("FSRS 无法计算同日复习"))?;
    Ok([next.again, next.hard, next.good, next.easy]
        .iter()
        .all(|s| {
            s.memory.stability.is_finite()
                && s.memory.stability > 0.0
                && (1.0..=10.0).contains(&s.memory.difficulty)
                && s.interval.is_finite()
        }))
}

/// @description 正式评分的预览和提交共用同一状态转换。
/// @param 不适用，数据类型。
/// @throws 不适用。
#[derive(Debug, Serialize)]
pub(crate) struct StudyOption {
    pub rating: u8,
    pub state: &'static str,
    pub step: Option<i64>,
    pub stability: f32,
    pub difficulty: f32,
    pub due_at_ms: i64,
    pub lapse: bool,
}

/// @description 先按实际经过时间更新 FSRS，再用短期步骤覆盖到期时间。
/// @param state、step、memory、last 来自同一张卡；now 为提交或预览时间；retention 为参数集保持率。
/// @throws 不一致的卡片快照、倒退的时钟或 FSRS 计算错误。
pub(crate) fn study_options(
    state: &str,
    step: Option<i64>,
    memory: Option<(f32, f32)>,
    last: Option<i64>,
    now: i64,
    retention: f32,
) -> Result<Vec<StudyOption>, AppError> {
    let valid_step = match state {
        "new" | "review" => step.is_none(),
        "learning" => matches!(step, Some(0 | 1)),
        "relearning" => step == Some(0),
        _ => false,
    };
    if !valid_step || (state == "new") != last.is_none() || last.is_some() != memory.is_some() {
        return Err(AppError::validation("卡片调度状态不一致"));
    }
    let elapsed = now
        .checked_sub(last.unwrap_or(now))
        .filter(|ms| *ms >= 0)
        .ok_or_else(|| AppError::new("CLOCK_ROLLBACK", "系统时间早于上次评分，请校准时间后重试"))?;
    let days = u32::try_from(elapsed / 86_400_000)
        .map_err(|_| AppError::validation("经过时间超出范围"))?;
    let states = FSRS::default()
        .next_states(
            memory.map(|(stability, difficulty)| MemoryState {
                stability,
                difficulty,
            }),
            retention,
            days,
        )
        .map_err(|_| AppError::validation("FSRS 无法计算记忆状态"))?;
    [states.again, states.hard, states.good, states.easy]
        .into_iter()
        .enumerate()
        .map(|(index, output)| {
            let rating = index as u8 + 1;
            let (next, next_step, minutes) = match (state, rating) {
                ("new" | "learning", 1) => ("learning", Some(0), 1),
                ("learning", 2) if step == Some(1) => ("learning", Some(1), 10),
                ("new" | "learning", 2) => ("learning", Some(0), 5),
                ("new", 3) | ("learning", 3) if step != Some(1) => ("learning", Some(1), 10),
                ("review" | "relearning", 1) => ("relearning", Some(0), 10),
                ("relearning", 2) => ("relearning", Some(0), 15),
                _ => ("review", None, 0),
            };
            let delay = if minutes == 0 {
                output.interval.clamp(1.0, 36500.0).round() as i64 * 86_400_000
            } else {
                minutes * 60_000
            };
            let due_at_ms = now
                .checked_add(delay)
                .ok_or_else(|| AppError::validation("到期时间超出范围"))?;
            Ok(StudyOption {
                rating,
                state: next,
                step: next_step,
                due_at_ms,
                stability: output.memory.stability,
                difficulty: output.memory.difficulty,
                lapse: state == "review" && rating == 1,
            })
        })
        .collect()
}

/// @description 以会话固定的 IANA 时区判定学习日；重叠取较早边界，跳时取首个有效时刻。
/// @param timezone 区域名称；hour 当地日切整点；now UTC 毫秒。
/// @throws 时区、日切或日期超出可表示范围。
pub(crate) fn study_day(timezone: &str, hour: i64, now: i64) -> Result<String, AppError> {
    use jiff::{tz::TimeZone, Timestamp};
    let error = |_| AppError::validation("学习时区或日期无效");
    if !(0..=6).contains(&hour) {
        return Err(AppError::validation("日切必须为 0 至 6 整点"));
    }
    let zone = TimeZone::get(timezone).map_err(error)?;
    let date = Timestamp::from_millisecond(now)
        .map_err(error)?
        .to_zoned(zone.clone())
        .date();
    let boundary = date.at(hour as i8, 0, 0, 0);
    let mut cut = zone
        .to_ambiguous_timestamp(boundary)
        .earlier()
        .map_err(error)?
        .as_millisecond();
    let local = |ms| {
        Ok::<_, jiff::Error>(
            Timestamp::from_millisecond(ms)?
                .to_zoned(zone.clone())
                .datetime(),
        )
    };
    if local(cut).map_err(error)? < boundary {
        // 跳时可能仅跨过半小时；不能直接把整点加一小时当作日切。
        let mut hi = zone
            .to_ambiguous_timestamp(boundary)
            .later()
            .map_err(error)?
            .as_millisecond();
        while cut < hi {
            let mid = cut + (hi - cut) / 2;
            if local(mid).map_err(error)? < boundary {
                cut = mid + 1;
            } else {
                hi = mid;
            }
        }
    }
    Ok(if now < cut {
        date.yesterday().map_err(error)?
    } else {
        date
    }
    .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn study_transitions_and_rollback() {
        let rows = [
            ("new", None, [1, 5, 10, 0]),
            ("learning", Some(0), [1, 5, 10, 0]),
            ("learning", Some(1), [1, 10, 0, 0]),
            ("review", None, [10, 0, 0, 0]),
            ("relearning", Some(0), [10, 15, 0, 0]),
        ];
        for (state, step, delays) in rows {
            let memory = (state != "new").then_some((2.3, 2.1));
            let last = memory.map(|_| 0);
            let options = study_options(state, step, memory, last, 0, 0.9).unwrap();
            for (option, minutes) in options.iter().zip(delays) {
                if minutes == 0 {
                    assert_eq!((option.state, option.step), ("review", None));
                    assert!(option.due_at_ms >= 86_400_000);
                } else {
                    assert_eq!(option.due_at_ms, minutes * 60_000);
                    assert_eq!(
                        option.state,
                        if matches!(state, "relearning" | "review") {
                            "relearning"
                        } else {
                            "learning"
                        }
                    );
                }
                assert_eq!(option.lapse, state == "review" && option.rating == 1);
            }
        }
        assert_eq!(
            study_options("review", None, Some((2.3, 2.1)), Some(1), 0, 0.9)
                .unwrap_err()
                .code,
            "CLOCK_ROLLBACK"
        );
    }

    #[test]
    fn session_day_resolves_clock_gaps_and_overlaps() {
        let zone = "America/New_York";
        assert_eq!(study_day(zone, 2, 1_710_053_940_000).unwrap(), "2024-03-09");
        assert_eq!(study_day(zone, 2, 1_710_054_000_000).unwrap(), "2024-03-10");
        assert_eq!(study_day(zone, 1, 1_730_610_000_000).unwrap(), "2024-11-03");
        assert_eq!(study_day(zone, 1, 1_730_613_600_000).unwrap(), "2024-11-03");
        assert!(study_day("Not/A_Zone", 4, 0).is_err());
    }

    #[test]
    fn upstream_initial_vector_and_determinism() {
        let actual = preview(1_793_404_800_000).unwrap();
        let expected = [
            (0.212, 6.4133),
            (1.2931, 5.1121707),
            (2.3065, 2.118104),
            (8.2956, 1.0),
        ];
        for (value, (stability, difficulty)) in actual.iter().zip(expected) {
            assert!((value.stability_days - stability).abs() < 0.00001);
            assert!((value.difficulty - difficulty).abs() < 0.00001);
            assert!((value.interval_days - stability).abs() < 0.00001);
        }
        assert_eq!(actual, preview(1_793_404_800_000).unwrap());
        assert_eq!(actual[0].due_at_ms, 1_793_404_860_000);
        assert!(verify_same_day().unwrap());
    }
}
