#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    NeedsAttention,
    Live,
    Working,
    AnswerReady,
    Connected,
    Idle,
}

impl TrayState {
    pub fn classify(
        pending_confirmation: bool,
        live_active: bool,
        task_active: bool,
        answer_ready: bool,
        connected: bool,
    ) -> Self {
        if pending_confirmation {
            Self::NeedsAttention
        } else if live_active {
            Self::Live
        } else if task_active {
            Self::Working
        } else if answer_ready {
            Self::AnswerReady
        } else if connected {
            Self::Connected
        } else {
            Self::Idle
        }
    }

    pub fn status(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::NeedsAttention, true) => "状态：等待确认",
            (Self::NeedsAttention, false) => "Status: needs confirmation",
            (Self::Live, true) => "状态：Live 进行中",
            (Self::Live, false) => "Status: Live active",
            (Self::Working, true) => "状态：正在工作",
            (Self::Working, false) => "Status: working",
            (Self::AnswerReady, true) => "状态：回答已就绪",
            (Self::AnswerReady, false) => "Status: answer ready",
            (Self::Connected, true) => "状态：已连接",
            (Self::Connected, false) => "Status: connected",
            (Self::Idle, true) => "状态：空闲",
            (Self::Idle, false) => "Status: idle",
        }
    }

    pub fn tooltip(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::NeedsAttention, true) => "Freefall · 等待你的确认",
            (Self::NeedsAttention, false) => "Freefall · waiting for your confirmation",
            (Self::Live, true) => "Freefall · Live 正在听见和回答",
            (Self::Live, false) => "Freefall · Live is listening and answering",
            (Self::Working, true) => "Freefall · 正在处理当前任务",
            (Self::Working, false) => "Freefall · working on the current task",
            (Self::AnswerReady, true) => "Freefall · 回答已准备好",
            (Self::AnswerReady, false) => "Freefall · answer ready",
            (Self::Connected, true) => "Freefall · 已连接，等待任务",
            (Self::Connected, false) => "Freefall · connected and ready",
            (Self::Idle, true) => "Freefall · 空闲，未执行任务",
            (Self::Idle, false) => "Freefall · idle",
        }
    }

    pub fn stoppable(self) -> bool {
        matches!(self, Self::NeedsAttention | Self::Live | Self::Working)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_attention_outranks_live_and_work() {
        assert_eq!(
            TrayState::classify(true, true, true, true, true),
            TrayState::NeedsAttention
        );
    }

    #[test]
    fn live_and_work_are_distinct_and_stoppable() {
        let live = TrayState::classify(false, true, true, false, true);
        assert_eq!(live, TrayState::Live);
        assert!(live.stoppable());

        let working = TrayState::classify(false, false, true, false, true);
        assert_eq!(working, TrayState::Working);
        assert!(working.stoppable());
    }

    #[test]
    fn idle_and_connected_states_do_not_enable_stop() {
        let connected = TrayState::classify(false, false, false, false, true);
        assert_eq!(connected, TrayState::Connected);
        assert!(!connected.stoppable());
        let idle = TrayState::classify(false, false, false, false, false);
        assert_eq!(idle, TrayState::Idle);
        assert!(!idle.stoppable());
    }
}
