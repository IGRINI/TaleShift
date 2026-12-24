use std::future::Future;

use futures::{stream, StreamExt};
use gml_persistence::DialogRuntime;

use crate::{with_chat, with_owned_chat, AppState};

pub(crate) fn schedule<Job, Output, Execution>(
    state: &AppState,
    chat_id: &str,
    kind: &'static str,
    prepare: fn(&DialogRuntime) -> Vec<Job>,
    execute: fn(AppState, Job) -> Execution,
    publish: fn(&mut DialogRuntime, Output),
) where
    Job: Send + 'static,
    Output: Send + 'static,
    Execution: Future<Output = Output> + Send + 'static,
{
    let lock = state.resource_lock(format!("background/{kind}/{chat_id}"));
    let Ok(mut permit) = lock.try_lock_owned() else {
        return;
    };
    let state = state.clone();
    let chat_id = chat_id.to_owned();
    tokio::spawn(async move {
        loop {
            let batch = with_chat(&state, chat_id.clone(), move |runtime| {
                let jobs = prepare(runtime);
                if jobs.is_empty() {
                    drop(permit);
                    return None;
                }
                Some((permit, jobs))
            })
            .await;
            let Ok(Some((guard, jobs))) = batch else {
                break;
            };
            permit = guard;
            let mut work = Vec::with_capacity(jobs.len());
            for job in jobs {
                let state = state.clone();
                let chat_id = chat_id.clone();
                work.push(async move {
                    let output = execute(state.clone(), job).await;
                    with_owned_chat(&state, chat_id, move |store, mut runtime| {
                        publish(&mut runtime, output);
                        store.save_owned(runtime)
                    })
                    .await
                });
            }
            let completed: Vec<_> = stream::iter(work).buffer_unordered(4).collect().await;
            if completed.iter().any(Result::is_err) {
                break;
            }
        }
    });
}
