// 截图会话状态机（纯函数，无 IO / 无锁）
//
// 只负责「阶段 + 当前 shot_id」的迁移；真正的窗口/线程/焦点动作由
// `services::screenshot` 执行。把分支集中到这里，begin/finish/cancel 的
// 边界（重复热键、采集期间取消、过期 shot_id）可以用表驱动测试固定下来。

/// 会话阶段
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    /// 已置位：采集 / 编码 / 等首帧，窗口还没显示
    Capturing,
    /// 窗口已显示，等用户选区
    Selecting,
}

/// 外部事件
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// 热键触发
    Trigger,
    /// 采集完成，图像已就绪（shot_id 已分配）
    Captured { shot_id: u64 },
    /// 窗口已显示
    Revealed,
    /// 复制 / 保存 / 取消 / 关闭；shot_id 用来拒绝过期请求
    Finish { shot_id: u64 },
    /// 用户取消 / 失焦 / CloseRequested
    Cancel,
    /// 采集或窗口创建失败
    Failed,
}

/// 需要执行的动作；参数由调用方从会话状态里取
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// 启动采集线程
    StartCapture,
    /// 等前端首帧（窗口已创建）
    AwaitFirstFrame,
    /// 显示窗口
    ShowWindow,
    /// 隐藏窗口
    HideWindow,
    /// 恢复截图前的前台窗口
    RestoreFocus,
    /// 清空当前图像与就绪标记
    ClearShot,
    /// 递增采集代次，让进行中的采集线程丢弃结果
    InvalidateCapture,
    /// 忽略（已激活时重复触发、过期 shot_id 等）
    Ignore,
}

/// 一次截图的会话状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Session {
    phase: Phase,
    shot_id: Option<u64>,
}

impl Session {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn shot_id(&self) -> Option<u64> {
        self.shot_id
    }

    pub fn is_idle(&self) -> bool {
        self.phase == Phase::Idle
    }
}

/// 状态迁移：`(phase, event) -> (phase, steps)`
///
/// - `Finish` 的 shot_id 与当前不一致时保留现场（延迟到达的 copy/save/cancel
///   不能作用到下一次截图）
/// - `Cancel` 在采集期间只作废代次，不碰窗口（窗口还没显示）
pub fn advance(session: &mut Session, event: Event) -> Vec<Step> {
    use Event::{Cancel, Captured, Failed, Finish, Revealed, Trigger};
    use Phase::{Capturing, Idle, Selecting};
    use Step::{
        AwaitFirstFrame, ClearShot, HideWindow, Ignore, InvalidateCapture, RestoreFocus,
        ShowWindow, StartCapture,
    };

    match (session.phase, event) {
        (Idle, Trigger) => {
            session.phase = Capturing;
            vec![StartCapture]
        }
        (Capturing | Selecting, Trigger) => vec![Ignore],

        (Capturing, Captured { shot_id }) => {
            session.shot_id = Some(shot_id);
            vec![AwaitFirstFrame]
        }
        (Idle | Selecting, Captured { .. }) => vec![Ignore],

        (Capturing, Revealed) => {
            session.phase = Selecting;
            vec![ShowWindow]
        }
        (Idle | Selecting, Revealed) => vec![Ignore],

        (Capturing | Selecting, Finish { shot_id }) => {
            if session.shot_id != Some(shot_id) {
                return vec![Ignore];
            }
            let was_selecting = session.phase == Selecting;
            session.phase = Idle;
            session.shot_id = None;
            if was_selecting {
                vec![HideWindow, RestoreFocus, ClearShot]
            } else {
                // 采集完成但还没显示：不需要隐藏窗口，也没有焦点要还
                vec![ClearShot]
            }
        }
        (Idle, Finish { .. }) => vec![Ignore],

        (Selecting, Cancel) => {
            session.phase = Idle;
            session.shot_id = None;
            vec![HideWindow, RestoreFocus, ClearShot]
        }
        (Capturing, Cancel) => {
            session.phase = Idle;
            session.shot_id = None;
            vec![InvalidateCapture, ClearShot]
        }
        (Idle, Cancel) => vec![Ignore],

        (Capturing, Failed) => {
            session.phase = Idle;
            session.shot_id = None;
            vec![InvalidateCapture, ClearShot]
        }
        (Idle | Selecting, Failed) => vec![Ignore],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(phase: Phase, shot_id: Option<u64>, event: Event) -> (Session, Vec<Step>) {
        let mut session = Session { phase, shot_id };
        let steps = advance(&mut session, event);
        (session, steps)
    }

    #[test]
    #[allow(non_snake_case)]
    fn 空闲时热键进入采集() {
        let (session, steps) = from(Phase::Idle, None, Event::Trigger);
        assert_eq!(session.phase(), Phase::Capturing);
        assert_eq!(steps, vec![Step::StartCapture]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 采集或选择中重复热键被忽略() {
        for phase in [Phase::Capturing, Phase::Selecting] {
            let (session, steps) = from(phase, Some(1), Event::Trigger);
            assert_eq!(session.phase(), phase);
            assert_eq!(steps, vec![Step::Ignore]);
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 采集完成记录shot_id() {
        let (session, steps) = from(Phase::Capturing, None, Event::Captured { shot_id: 7 });
        assert_eq!(session.shot_id(), Some(7));
        assert_eq!(session.phase(), Phase::Capturing);
        assert_eq!(steps, vec![Step::AwaitFirstFrame]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 显示后进入选择阶段() {
        let (session, steps) = from(Phase::Capturing, Some(7), Event::Revealed);
        assert_eq!(session.phase(), Phase::Selecting);
        assert_eq!(steps, vec![Step::ShowWindow]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 选择阶段结束后隐藏并恢复焦点() {
        let (session, steps) = from(Phase::Selecting, Some(7), Event::Finish { shot_id: 7 });
        assert!(session.is_idle());
        assert_eq!(session.shot_id(), None);
        assert_eq!(
            steps,
            vec![Step::HideWindow, Step::RestoreFocus, Step::ClearShot]
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 过期的finish保留现场() {
        let (session, steps) = from(Phase::Selecting, Some(7), Event::Finish { shot_id: 9 });
        assert_eq!(session.phase(), Phase::Selecting);
        assert_eq!(session.shot_id(), Some(7));
        assert_eq!(steps, vec![Step::Ignore]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 采集期间取消只作废代次() {
        let (session, steps) = from(Phase::Capturing, None, Event::Cancel);
        assert!(session.is_idle());
        assert_eq!(steps, vec![Step::InvalidateCapture, Step::ClearShot]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 选择期间取消关闭窗口() {
        let (session, steps) = from(Phase::Selecting, Some(7), Event::Cancel);
        assert!(session.is_idle());
        assert_eq!(
            steps,
            vec![Step::HideWindow, Step::RestoreFocus, Step::ClearShot]
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 空闲时取消无动作() {
        let (session, steps) = from(Phase::Idle, None, Event::Cancel);
        assert!(session.is_idle());
        assert_eq!(steps, vec![Step::Ignore]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 采集失败回到空闲并作废代次() {
        let (session, steps) = from(Phase::Capturing, None, Event::Failed);
        assert!(session.is_idle());
        assert_eq!(steps, vec![Step::InvalidateCapture, Step::ClearShot]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 窗口未显示时的finish只清图() {
        let (session, steps) = from(Phase::Capturing, Some(7), Event::Finish { shot_id: 7 });
        assert!(session.is_idle());
        assert_eq!(steps, vec![Step::ClearShot]);
    }
}
