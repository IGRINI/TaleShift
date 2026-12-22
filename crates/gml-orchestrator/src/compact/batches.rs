use std::future::Future;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures_util::{stream::FuturesUnordered, StreamExt};
use gml_llm::Backend;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

const CONCURRENCY: usize = 3;

tokio::task_local! {
    static REPORT: Box<dyn Fn(Value) + Send + Sync>;
}

pub async fn with_progress<T>(
    report: impl Fn(Value) + Send + Sync + 'static,
    work: impl Future<Output = T>,
) -> T {
    REPORT.scope(Box::new(report), work).await
}

struct Counts {
    done: usize,
    total: usize,
    time: Duration,
}

pub(crate) struct Progress {
    scope: &'static str,
    slots: Semaphore,
    counts: Mutex<Counts>,
}

impl Progress {
    pub(crate) fn new(scope: &'static str, total: usize) -> Self {
        let progress = Self {
            scope,
            slots: Semaphore::new(CONCURRENCY),
            counts: Mutex::new(Counts {
                done: 0,
                total,
                time: Duration::ZERO,
            }),
        };
        progress.update(None, 0);
        progress
    }

    fn update(&self, finished: Option<Duration>, extra: usize) {
        let mut counts = self.counts.lock().unwrap();
        counts.total += extra;
        if let Some(duration) = finished {
            counts.done += 1;
            counts.time += duration;
        }
        let remaining = counts.total.saturating_sub(counts.done);
        let eta = (counts.done > 0).then(|| {
            let mean = counts.time.as_secs_f64() / counts.done as f64;
            (mean * remaining.div_ceil(CONCURRENCY) as f64).ceil() as u64
        });
        let _ = REPORT.try_with(|send| {
            send(json!({
                "scope": self.scope,
                "completed": counts.done,
                "total": counts.total,
                "eta_seconds": eta,
            }))
        });
    }

    pub(crate) async fn run<T>(
        &self,
        work: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        let _permit = self.slots.acquire().await.map_err(|e| e.to_string())?;
        let started = Instant::now();
        let value = work.await?;
        self.update(Some(started.elapsed()), 0);
        Ok(value)
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        let _ = REPORT.try_with(|send| send(Value::Null));
    }
}

pub(crate) fn chunks(text: &str, limit: usize) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() || limit == 0 {
            return None;
        }
        let cut = rest
            .char_indices()
            .nth(limit)
            .map(|(i, _)| {
                rest[..i]
                    .rfind('\n')
                    .filter(|n| *n >= i / 2)
                    .map_or(i, |n| n + 1)
            })
            .unwrap_or(rest.len());
        let (part, tail) = rest.split_at(cut);
        rest = tail;
        Some(part)
    })
}

pub(crate) enum Summary<'a> {
    Gm(&'a [String]),
    Npc(String),
    Public,
}

impl Summary<'_> {
    async fn summarize(
        &self,
        client: &dyn Backend,
        part: &str,
        limit: usize,
    ) -> Result<String, String> {
        let result = match self {
            Self::Npc(system) => {
                let messages = json!([
                    {"role":"system","content":system},
                    {"role":"user","content":part},
                ]);
                client
                    .chat(
                        &messages,
                        None,
                        Some(true),
                        gml_types::Role::Compact.as_str(),
                    )
                    .await
                    .map(|out| out.content)
            }
            Self::Gm(names) => client.summarize(part, names).await,
            Self::Public => client.summarize(part, &[]).await,
        };
        let result = result.map_err(|e| e.to_string())?;
        let text = result.trim();
        if text.is_empty() || text.chars().count() > limit {
            return Err("Empty or oversized history summary".into());
        }
        Ok(text.to_owned())
    }

    pub(crate) fn planned(&self, text: &str, limit: usize) -> usize {
        let n = chunks(text, limit).count();
        n + usize::from(n > 1 && !matches!(self, Self::Public))
    }

    pub(crate) async fn reduce(
        &self,
        client: &dyn Backend,
        mut text: String,
        limit: usize,
        progress: &Progress,
    ) -> Result<String, String> {
        if limit == 0 || text.trim().is_empty() {
            return Err("Missing history or invalid compression budget".into());
        }
        loop {
            let reduced = {
                let mut pending = FuturesUnordered::new();
                let mut parts = Vec::new();
                let mut input = chunks(&text, limit).enumerate();
                loop {
                    while pending.len() < CONCURRENCY {
                        let Some((i, part)) = input.next() else { break };
                        parts.push(String::new());
                        pending.push(async move {
                            (i, progress.run(self.summarize(client, part, limit)).await)
                        });
                    }
                    let Some((i, summary)) = pending.next().await else {
                        break;
                    };
                    parts[i] = summary?;
                }
                if parts.len() == 1 {
                    return Ok(parts.remove(0));
                }
                parts.join("\n")
            };
            let size = reduced.chars().count();
            if matches!(self, Self::Public) && size <= limit {
                return Ok(reduced);
            }
            if size >= text.chars().count() {
                return Err("Summary exceeds the compression budget".into());
            }
            let reserved = usize::from(!matches!(self, Self::Public));
            let extra = self.planned(&reduced, limit).saturating_sub(reserved);
            if extra > 0 {
                progress.update(None, extra);
            }
            text = reduced;
        }
    }
}
