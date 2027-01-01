//! Thread status with the precedence of upstream's `resolveThreadStatusPill`
//! (`apps/web/src/components/Sidebar.logic.ts` and `client-runtime/state/threadStatus.ts`).

use crate::shell::ThreadShell;

/// Ordered by precedence: the smallest is the most pressing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    PendingApproval,
    AwaitingInput,
    NeedsYou,
    GuestRequest,
    Connecting,
    Reconnecting,
    Offline,
    SettingUp,
    Working,
    Limited,
    Waiting,
    Failed,
    PlanReady,
    Completed,
    Idle,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::PendingApproval => "aprovação pendente",
            Self::AwaitingInput => "aguarda resposta",
            Self::NeedsYou => "precisa de você",
            Self::GuestRequest => "pedido de convidado",
            Self::Connecting => "conectando",
            Self::Reconnecting => "reconectando",
            Self::Offline => "offline",
            Self::SettingUp => "preparando",
            Self::Working => "trabalhando",
            Self::Limited => "limite de uso",
            Self::Waiting => "em espera",
            Self::Failed => "falhou",
            Self::PlanReady => "plano pronto",
            Self::Completed => "concluído",
            Self::Idle => "ocioso",
        }
    }
}

/// What a subagent asks of the user, rolled up to its parent. Ordered by strength.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SubagentRequest {
    UserInput,
    UserOnlyInput,
    Approval,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Connected,
    Connecting,
    Reconnecting,
    Offline,
}

pub fn resolve(
    thread: &ThreadShell,
    subagent: Option<SubagentRequest>,
    connection: Connection,
) -> Status {
    if thread.has_pending_approval() || subagent == Some(SubagentRequest::Approval) {
        return Status::PendingApproval;
    }
    let asks_user = thread.request_kind.as_deref() == Some("user_input");
    let waits_on_user = thread.waits_on_user();
    if asks_user || waits_on_user || subagent.is_some() {
        let only_action = subagent.is_none() && !asks_user && waits_on_user;
        return if only_action {
            Status::NeedsYou
        } else {
            Status::AwaitingInput
        };
    }
    if thread.pending_guest_messages > 0 {
        return Status::GuestRequest;
    }

    let runtime = thread.runtime_status();
    let runtime = runtime.as_deref();
    let holds = thread.background_holds_completion();
    if runtime.is_some_and(is_active) || (runtime == Some("idle") && holds) {
        match connection {
            Connection::Connected => {}
            Connection::Connecting => return Status::Connecting,
            Connection::Reconnecting => return Status::Reconnecting,
            Connection::Offline => return Status::Offline,
        }
    }

    match runtime {
        Some("running") if thread.blocked_on_thread_wait => return Status::Waiting,
        Some("preparing") => return Status::SettingUp,
        Some("queued" | "starting" | "running" | "waiting") => return Status::Working,
        Some("idle") => return Status::Waiting,
        Some("failed") if thread.last_error_class.as_deref() == Some("usage_limit") => {
            return Status::Limited;
        }
        Some("failed") if thread.has_unseen_failure() => return Status::Failed,
        _ => {}
    }

    if thread.has_unseen_denial() {
        Status::NeedsYou
    } else if holds {
        Status::Waiting
    } else if thread.plan_ready() {
        Status::PlanReady
    } else if thread.has_unseen_completion() {
        Status::Completed
    } else {
        Status::Idle
    }
}

pub fn is_active(status: &str) -> bool {
    matches!(
        status,
        "preparing" | "queued" | "starting" | "running" | "waiting"
    )
}
