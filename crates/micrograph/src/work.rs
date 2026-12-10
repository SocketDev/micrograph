use std::time::Instant;

use serde::Serialize;

use crate::util::js::number;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Budget {
    Steps,
    Time,
    Memory,
}

impl Budget {
    pub fn name(self) -> &'static str {
        match self {
            Budget::Steps => "steps",
            Budget::Time => "time",
            Budget::Memory => "memory",
        }
    }
}

#[derive(Debug)]
pub enum Fail {
    Budget { budget: Budget, message: String },
    // A path search's own cap, reported as a steps failure.
    Steps(String),
    Unanswerable(String),
    Query { rule: Rule, message: String },
    // Thrown, not reported: a document or spec the engine cannot read.
    Record { rule: String, message: String },
    Error(String),
}

pub type Done<T> = Result<T, Fail>;

pub fn error<T>(message: impl Into<String>) -> Done<T> {
    Err(Fail::Error(message.into()))
}

/// The rule a query breaks; the wrapper names each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Sort,
    Overlay,
    Ref,
    Limit,
    Param,
    Spec,
    Value,
}

impl Rule {
    pub const ALL: [Rule; 7] = [
        Rule::Sort,
        Rule::Overlay,
        Rule::Ref,
        Rule::Limit,
        Rule::Param,
        Rule::Spec,
        Rule::Value,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Rule::Sort => "sort",
            Rule::Overlay => "overlay",
            Rule::Ref => "ref",
            Rule::Limit => "limit",
            Rule::Param => "param",
            Rule::Spec => "spec",
            Rule::Value => "value",
        }
    }
}

pub fn query_error<T>(rule: Rule, message: String) -> Done<T> {
    Err(Fail::Query { rule, message })
}

pub fn budget_error(operator: &str, limit: f64, budget: Budget) -> Fail {
    let over = match budget {
        Budget::Steps => format!("needs more than {} steps", number(limit)),
        Budget::Time => format!("takes more than {} ms", number(limit)),
        Budget::Memory => format!("keeps more than {} values", number(limit)),
    };
    Fail::Budget {
        budget,
        message: format!("{operator} {over}"),
    }
}

const STEPS_PER_CLOCK: f64 = 4096.0;

/// The limits a run is metered against, its time counted from when it was asked for.
pub struct Meter {
    pub budget: f64,
    pub time_limit_ms: f64,
    pub memory_limit: f64,
    pub asked: Instant,
}

impl Meter {
    pub fn checked(&self) -> Done<()> {
        for (name, limit) in [
            ("budget", self.budget),
            ("time limit", self.time_limit_ms),
            ("memory limit", self.memory_limit),
        ] {
            if limit.is_nan() {
                return query_error(Rule::Limit, format!("The {name} is no number"));
            }
        }
        Ok(())
    }
}

/// What a run took: its time, steps and the values it holds: its new cache
/// entries, and for a listing what it returns and ranks it by.
#[derive(Serialize)]
pub struct Stats {
    pub ms: f64,
    pub steps: f64,
    pub held: f64,
}

/// A run's meter: steps, wall time from when the run was asked for, and the
/// values it holds.
pub struct Work {
    pub operator: String,
    pub limit: f64,
    pub time_limit_ms: f64,
    pub memory_limit: f64,
    pub spent: f64,
    pub held: f64,
    started: Instant,
    clock_at: f64,
}

impl Work {
    pub fn new(operator: &str, meter: &Meter) -> Self {
        Work {
            operator: operator.to_string(),
            limit: meter.budget,
            time_limit_ms: meter.time_limit_ms,
            memory_limit: meter.memory_limit,
            spent: 0.0,
            held: 0.0,
            started: meter.asked,
            clock_at: if meter.time_limit_ms == f64::INFINITY {
                f64::INFINITY
            } else {
                STEPS_PER_CLOCK
            },
        }
    }

    pub fn stats(&self) -> Stats {
        Stats {
            ms: self.ms(),
            steps: self.spent,
            held: self.held,
        }
    }

    pub fn hold(&mut self, values: f64) -> Done<()> {
        self.held += values;
        if self.held > self.memory_limit {
            return Err(budget_error(
                &self.operator,
                self.memory_limit,
                Budget::Memory,
            ));
        }
        Ok(())
    }

    pub fn step(&mut self, count: f64) -> Done<()> {
        self.spent += count;
        if self.spent > self.limit {
            return Err(budget_error(&self.operator, self.limit, Budget::Steps));
        }
        if self.spent >= self.clock_at {
            self.clock_at = self.spent + STEPS_PER_CLOCK;
            if self.ms() > self.time_limit_ms {
                return Err(budget_error(
                    &self.operator,
                    self.time_limit_ms,
                    Budget::Time,
                ));
            }
        }
        Ok(())
    }

    pub fn steps(&mut self, count: usize) -> Done<()> {
        self.step(count as f64)
    }

    pub fn one(&mut self) -> Done<()> {
        self.step(1.0)
    }

    pub fn ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    pub fn left(&self) -> f64 {
        (self.limit - self.spent).max(0.0)
    }
}
