//! Conservative, display-only summaries of todo state and goal assessments.

use jcode_base::todo::TodoGoal;
use jcode_sdk::todo;

/// A live wait already has progress UI. Never infer this from the notice text:
/// a single skip can also contain a sign-in request or a blocked goal.
pub fn only_waiting_on_live_work(state: &todo::TodoSnapshot) -> bool {
    let mut waiting = false;
    for item in state
        .todos
        .iter()
        .filter(|item| todo::is_incomplete_todo(item))
    {
        if todo::todo_requires_user_auth(item)
            || todo::todo_goal_cannot_complete(item, &state.goals)
        {
            return false;
        }
        let worker_running = item
            .assigned_to
            .as_ref()
            .is_some_and(|id| state.running_workers.contains(id));
        if !worker_running
            && !todo::todo_waits_on_running_task(item, |id| {
                state.running_background_tasks.iter().any(|task| task == id)
            })
        {
            return false;
        }
        waiting = true;
    }
    // A separate goal may still need attention even if every open todo waits.
    waiting && todo::undelivered_goal_message(&state.todos, &state.goals).is_none()
}

/// Collapse goal assessments into one overall display row.
///
/// Unknown quality or delivery values remain unknown, rather than allowing a
/// completed lane to hide an unassessed or unfinished lane. This synthetic goal
/// must not be persisted or used to decide whether individual lanes may stop.
pub fn aggregate(goals: &[TodoGoal]) -> Option<TodoGoal> {
    let first = goals.first()?;
    if goals.len() == 1 {
        return Some(first.clone());
    }

    // Option's ordering deliberately makes None weaker than every known value.
    let mut summary = TodoGoal {
        closed_feedback_loop: goals
            .iter()
            .map(|goal| goal.closed_feedback_loop)
            .min()
            .flatten(),
        feedback_loop_relevance: goals
            .iter()
            .map(|goal| goal.feedback_loop_relevance)
            .min()
            .flatten(),
        feedback_loop_coverage: goals
            .iter()
            .map(|goal| goal.feedback_loop_coverage)
            .min()
            .flatten(),
        feedback_loop_traceability: goals
            .iter()
            .map(|goal| goal.feedback_loop_traceability)
            .min()
            .flatten(),
        delivery_state: goals.iter().map(|goal| goal.delivery_state).min().flatten(),
        autonomy: goals.iter().map(|goal| goal.autonomy).min().flatten(),
        // Difficulty sets requirements, not progress. Keep the strictest known
        // requirement even when another lane has not assessed its difficulty.
        difficulty: goals.iter().filter_map(|goal| goal.difficulty).max(),
        iteration_maturity: goals
            .iter()
            .map(|goal| goal.iteration_maturity)
            .min()
            .flatten(),
        feedback_loop: combined_text(goals, |goal| goal.feedback_loop.as_deref()),
        stopping_evidence: combined_text(goals, |goal| goal.stopping_evidence.as_deref()),
        // One impossible lane does not make every other lane impossible. Only
        // carry this stop signal when every lane provides a nonempty reason.
        cannot_complete: combined_text(goals, |goal| goal.cannot_complete.as_deref()),
        // Histories from different lanes are not an overall time series.
        ..TodoGoal::default()
    };
    // Terminal maturity variants are different stopping reasons, not ordered
    // degrees of success. Do not invent one shared reason for mixed outcomes.
    if summary
        .iteration_maturity
        .is_some_and(|state| state.permits_completion())
        && goals
            .iter()
            .any(|goal| goal.iteration_maturity != summary.iteration_maturity)
    {
        summary.iteration_maturity = None;
    }
    Some(summary)
}

fn combined_text(goals: &[TodoGoal], field: fn(&TodoGoal) -> Option<&str>) -> Option<String> {
    let entries: Option<Vec<_>> = goals
        .iter()
        .enumerate()
        .map(|(index, goal)| {
            let text = field(goal)?.trim();
            if text.is_empty() {
                return None;
            }
            let label = goal
                .group
                .as_deref()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Goal {}", index + 1));
            Some(format!("{label}: {text}"))
        })
        .collect();
    entries.map(|entries| entries.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jcode_base::todo::{
        Autonomy, Difficulty, FeedbackLoopCoverage, FeedbackLoopRelevance, FeedbackLoopState,
        FeedbackLoopTraceability, IterationMaturity,
    };

    #[test]
    fn only_confirmed_live_dependencies_count_as_waits() {
        let mut state = todo::TodoSnapshot::default();
        assert!(!only_waiting_on_live_work(&state));
        state.todos.push(todo::TodoItem {
            status: "pending".into(),
            waiting_on: vec!["finished".into(), "build".into()],
            ..Default::default()
        });
        state.running_background_tasks.push("unrelated".into());
        assert!(!only_waiting_on_live_work(&state));
        state.running_background_tasks.push("build".into());
        assert!(only_waiting_on_live_work(&state));
        state.todos.push(todo::TodoItem {
            status: "in_progress".into(),
            assigned_to: Some("worker".into()),
            ..Default::default()
        });
        assert!(!only_waiting_on_live_work(&state));
        state.running_workers.push("worker".into());
        assert!(only_waiting_on_live_work(&state));
        state.todos[0].status = "done".into();
        assert!(only_waiting_on_live_work(&state));
        state.todos[1].status = "cancelled".into();
        assert!(!only_waiting_on_live_work(&state));
    }

    #[test]
    fn live_work_must_not_silence_blockers_or_independent_delivery_gaps() {
        let mut state = todo::TodoSnapshot {
            todos: vec![todo::TodoItem {
                status: "pending".into(),
                waiting_on: vec!["build".into()],
                ..Default::default()
            }],
            running_background_tasks: vec!["build".into()],
            ..Default::default()
        };
        state.todos[0].requires_user_auth = Some(todo::TodoUserAuth {
            reason: "Sign in".into(),
        });
        assert!(!only_waiting_on_live_work(&state));
        state.todos[0].requires_user_auth = None;
        state.goals.push(TodoGoal {
            cannot_complete: Some("Source data unavailable".into()),
            ..Default::default()
        });
        assert!(!only_waiting_on_live_work(&state));
        state.goals[0] = TodoGoal {
            group: Some("other goal".into()),
            delivery_state: Some(todo::DeliveryState::PartiallyDelivered),
            ..Default::default()
        };
        assert!(!only_waiting_on_live_work(&state));
    }

    fn completed() -> TodoGoal {
        TodoGoal {
            group: Some("Completed lane".into()),
            closed_feedback_loop: Some(FeedbackLoopState::Closed),
            feedback_loop_relevance: Some(FeedbackLoopRelevance::AcceptanceAligned),
            feedback_loop_coverage: Some(FeedbackLoopCoverage::EdgeAndIntegrationPaths),
            feedback_loop_traceability: Some(FeedbackLoopTraceability::Complete),
            // Use a wire value recognized by both the pinned and development SDKs.
            delivery_state: Some(
                serde_json::from_value(serde_json::json!("outcome_delivered")).unwrap(),
            ),
            difficulty: Some(Difficulty::Involved),
            autonomy: Some(Autonomy::Stewardship),
            iteration_maturity: Some(IterationMaturity::OutcomeReached),
            feedback_loop: Some("Integration tests".into()),
            stopping_evidence: Some("All acceptance checks passed".into()),
            ..TodoGoal::default()
        }
    }

    #[test]
    fn zero_goals_have_no_summary() {
        assert_eq!(aggregate(&[]), None);
    }

    #[test]
    fn one_goal_preserves_every_field() {
        let mut goal = completed();
        goal.closed_feedback_loop_history =
            vec![FeedbackLoopState::Weak, FeedbackLoopState::Closed];
        goal.cannot_complete = Some("External constraint".into());
        assert_eq!(aggregate(&[goal.clone()]), Some(goal));
    }

    #[test]
    fn completed_lane_cannot_hide_in_progress_lane() {
        let mut active = completed();
        active.group = Some("Active lane".into());
        active.closed_feedback_loop = Some(FeedbackLoopState::Weak);
        active.feedback_loop_relevance = Some(FeedbackLoopRelevance::Synthetic);
        active.feedback_loop_coverage = Some(FeedbackLoopCoverage::Narrow);
        active.feedback_loop_traceability = Some(FeedbackLoopTraceability::Unmapped);
        active.delivery_state =
            Some(serde_json::from_value(serde_json::json!("change_made")).unwrap());
        active.autonomy = Some(Autonomy::RequestedOnly);
        active.iteration_maturity = Some(IterationMaturity::Improving);
        let summary = aggregate(&[completed(), active.clone()]).unwrap();
        assert_eq!(summary.closed_feedback_loop, active.closed_feedback_loop);
        assert_eq!(
            summary.feedback_loop_relevance,
            active.feedback_loop_relevance
        );
        assert_eq!(
            summary.feedback_loop_coverage,
            active.feedback_loop_coverage
        );
        assert_eq!(
            summary.feedback_loop_traceability,
            active.feedback_loop_traceability
        );
        assert_eq!(summary.delivery_state, active.delivery_state);
        assert_eq!(summary.autonomy, active.autonomy);
        assert_eq!(summary.iteration_maturity, active.iteration_maturity);
        assert!(summary.group.is_none());
        assert!(summary.closed_feedback_loop_history.is_empty());
        assert_eq!(
            aggregate(&[active.clone(), completed()])
                .unwrap()
                .delivery_state,
            active.delivery_state
        );
    }

    #[test]
    fn missing_assessments_stay_missing() {
        let summary = aggregate(&[completed(), TodoGoal::default()]).unwrap();
        assert_eq!(summary.closed_feedback_loop, None);
        assert_eq!(summary.feedback_loop_relevance, None);
        assert_eq!(summary.feedback_loop_coverage, None);
        assert_eq!(summary.feedback_loop_traceability, None);
        assert_eq!(summary.delivery_state, None);
        assert_eq!(summary.autonomy, None);
        assert_eq!(summary.iteration_maturity, None);
        assert_eq!(summary.feedback_loop, None);
        assert_eq!(summary.stopping_evidence, None);
        assert_eq!(summary.difficulty, Some(Difficulty::Involved));
    }

    #[test]
    fn strictest_requirements_are_preserved() {
        let mut routine = completed();
        routine.difficulty = Some(Difficulty::Routine);
        routine.feedback_loop_coverage = Some(FeedbackLoopCoverage::MainPaths);
        routine.feedback_loop_relevance = Some(FeedbackLoopRelevance::Representative);
        routine.feedback_loop_traceability = Some(FeedbackLoopTraceability::Partial);
        let summary = aggregate(&[completed(), routine]).unwrap();
        assert_eq!(summary.difficulty, Some(Difficulty::Involved));
        assert!(!jcode_base::todo::feedback_loop_coverage_passes(&summary));
        assert!(!jcode_base::todo::feedback_loop_relevance_passes(&summary));
        assert!(!jcode_base::todo::feedback_loop_traceability_passes(
            &summary
        ));
    }

    #[test]
    fn impossibility_requires_every_lane_and_retains_reasons() {
        let mut first = completed();
        first.cannot_complete = Some("Dependency unavailable".into());
        assert!(
            aggregate(&[first.clone(), completed()])
                .unwrap()
                .cannot_complete
                .is_none()
        );
        let mut second = completed();
        second.group = Some("Other lane".into());
        second.cannot_complete = Some("Hardware unavailable".into());
        let summary = aggregate(&[first, second]).unwrap();
        assert_eq!(
            summary.cannot_complete.as_deref(),
            Some("Completed lane: Dependency unavailable\nOther lane: Hardware unavailable")
        );
    }

    #[test]
    fn differing_terminal_reasons_are_not_a_shared_outcome() {
        let mut other = completed();
        other.iteration_maturity = Some(IterationMaturity::BudgetExhausted);
        assert_eq!(
            aggregate(&[completed(), other]).unwrap().iteration_maturity,
            None
        );
    }
}
