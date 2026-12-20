//! Translate the recurrence controls to the shared calendar grammar.

use super::{
    parse::{Form, parse},
    schedule::{Preset, RuleField as F, Schedule},
};
use jiff::civil::Time;
use sillok_core::schedule::rule::{Cadence, Hours, Missing, Pattern, Period};

impl Schedule {
    /// Only a blank goal schedule can omit all times.
    pub(super) fn cadence(&self, times: Vec<Time>) -> Form<Cadence> {
        if times.len() > 1
            && matches!(
                self.preset,
                Preset::Once | Preset::Local | Preset::Interval | Preset::After
            )
        {
            return Err("This cadence uses one start time.");
        }
        let step = self.get(F::Step);
        let missing = if self.last {
            Missing::LastValid
        } else {
            Missing::Skip
        };
        let week_start = if matches!(self.preset, Preset::Weekly | Preset::WeeklyGoal) {
            let day: u8 = match parse(self.get(F::WeekStart), "Set the week start from 1 to 7.") {
                Ok(value) => value,
                Err(error) => return Err(error),
            };
            if !(1..=7).contains(&day) {
                return Err("Use 1 for Monday through 7 for Sunday.");
            }
            day - 1
        } else {
            0
        };
        let mode = match self.preset {
            Preset::Once => Cadence::Once,
            Preset::After => {
                let minutes = match parse(step, "Enter minutes since completion.") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Cadence::After { minutes }
            }
            Preset::DailyGoal | Preset::WeeklyGoal => {
                let target = match parse(self.get(F::Target), "Enter a positive goal.") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let period = if self.preset == Preset::WeeklyGoal {
                    Period::Week { week_start }
                } else {
                    Period::Day
                };
                Cadence::Goal {
                    target,
                    period,
                    reminders: times,
                }
            }
            Preset::Interval => {
                let minutes = match parse(step, "Enter a positive interval in minutes.") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let within = if self.get(F::WindowStart).is_empty() {
                    None
                } else {
                    let start =
                        match parse(self.get(F::WindowStart), "Enter the first allowed hour.") {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                    let end = match parse(self.get(F::WindowEnd), "Enter the end hour.") {
                        Ok(value) => value,
                        Err(error) => return Err(error),
                    };
                    Some(Hours { start, end })
                };
                Cadence::Interval { minutes, within }
            }
            Preset::Local => {
                let minutes = match parse(step, "Enter a whole number of minutes.") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let end = match parse(self.get(F::WindowEnd), "Enter an end time.") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                Cadence::Local {
                    minutes,
                    days: self.days,
                    end,
                }
            }
            calendar => {
                let every = match parse(step, "Enter an interval from 1 to 100.") {
                    Ok(value) => value,
                    Err(error) => return Err(error),
                };
                let pattern = match calendar {
                    Preset::Daily => Pattern::Daily,
                    Preset::Weekly => Pattern::Weekly {
                        days: self.days,
                        week_start,
                    },
                    Preset::Monthly => {
                        let day = match parse(self.get(F::MonthDay), "Choose a day from 1 to 31.") {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                        Pattern::Monthly { day, missing }
                    }
                    Preset::Yearly => {
                        let day = match parse(self.get(F::MonthDay), "Choose a day from 1 to 31.") {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                        let month = match parse(self.get(F::Month), "Choose a month from 1 to 12.")
                        {
                            Ok(value) => value,
                            Err(error) => return Err(error),
                        };
                        Pattern::Yearly {
                            month,
                            day,
                            missing,
                        }
                    }
                    Preset::LastWeekday => Pattern::LastWeekday,
                    _ => return Err("Choose a calendar pattern."),
                };
                Cadence::Calendar {
                    every,
                    pattern,
                    times,
                }
            }
        };
        Ok(mode)
    }
}
