mod app;
mod effect;
mod terminal;
mod ui;

use std::env;
use std::io::{self, IsTerminal};
use std::time::Duration;

use crossterm::event::{Event, EventStream, KeyEventKind};
#[cfg(unix)]
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{self, MissedTickBehavior};

use self::app::{App, AppAction};
use self::effect::{EffectEvent, EffectResult};
use self::terminal::{PanicRestoreGuard, TerminalSession};
use self::ui::Theme;
use crate::cli::{Cli, ThemeArg};
use crate::client::{CoragridClient, RefusalObserver};
use crate::config::EffectiveConfig;
use crate::error::CgdError;
use crate::signals::{TuiSignal, TuiSignals};

pub(crate) const DEFAULT_TUI_SEARCH_PAGE_SIZE: u16 = 50;

#[derive(Debug, Clone, Copy)]
pub struct TuiOptions {
    pub mouse: bool,
    pub theme: ThemeArg,
    pub search_page_size: u16,
}

pub fn is_suitable(cli: &Cli) -> bool {
    if cli.output.is_some() || cli.json || cli.quiet {
        return false;
    }
    if env::var_os("CI").is_some()
        || env::var("TERM").is_ok_and(|terminal| terminal.eq_ignore_ascii_case("dumb"))
    {
        return false;
    }
    io::stdin().is_terminal() && io::stdout().is_terminal() && io::stderr().is_terminal()
}

pub async fn run(config: EffectiveConfig, options: TuiOptions) -> Result<(), CgdError> {
    let client = CoragridClient::new(&config)?;
    let mut signals = TuiSignals::new().map_err(|error| {
        CgdError::Internal(format!("cannot initialize signal handling: {error}"))
    })?;
    let _panic_restore = PanicRestoreGuard::install(options.mouse);
    let mut terminal = TerminalSession::enter(options.mouse)?;
    let theme = Theme::from_argument(options.theme);
    // Each read runs as a local task on the view's thread: see `Effects`.
    tokio::task::LocalSet::new()
        .run_until(run_loop(
            &mut terminal,
            client,
            config,
            theme,
            options.search_page_size,
            &mut signals,
        ))
        .await
}

async fn run_loop(
    terminal: &mut TerminalSession,
    client: CoragridClient,
    config: EffectiveConfig,
    theme: Theme,
    search_page_size: u16,
    signals: &mut TuiSignals,
) -> Result<(), CgdError> {
    let mut app = App::new(&config.warnings, search_page_size);
    let mut events = EventStream::new();
    let mut effects = Effects::new(client);
    let mut ticks = time::interval(Duration::from_millis(250));
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let caller_lookup = app.start_caller_lookup(false);
    effects.act(caller_lookup);

    loop {
        effects.drain(&mut app);
        terminal
            .terminal_mut()
            .draw(|frame| ui::render(frame, &mut app, theme, &config))
            .map_err(CgdError::from)?;
        if app.should_quit {
            break;
        }

        tokio::select! {
            event = events.next() => match event {
                #[cfg(unix)]
                Some(Ok(Event::Key(key)))
                    if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
                        && is_suspend_key(key) =>
                {
                    effects.drain(&mut app);
                    terminal.suspend()?;
                }
                Some(Ok(event)) => handle_input(&mut app, &mut effects, event),
                Some(Err(error)) => return Err(CgdError::Io(error)),
                None => {
                    return Err(CgdError::Unavailable(
                        "terminal event stream ended unexpectedly".to_owned(),
                    ));
                }
            },
            Some(event) = effects.receiver.recv() => effects.apply(&mut app, event),
            _ = ticks.tick() => app.tick(),
            signal = signals.recv() => {
                effects.drain(&mut app);
                let signal = signal.map_err(|error| CgdError::Internal(
                    format!("cannot listen for terminal interruption: {error}")
                ))?;
                #[cfg(unix)]
                if signal == TuiSignal::Suspend {
                    terminal.suspend()?;
                    continue;
                }
                match (signal, effects.active.take()) {
                    (TuiSignal::Interrupt, Some(task)) => {
                        task.abort();
                        app.cancel_active_request();
                    }
                    (_, task) => {
                        if let Some(task) = task {
                            task.abort();
                        }
                        app.should_quit = true;
                    }
                }
            }
        }
    }
    if let Some(task) = effects.active {
        task.abort();
    }
    Ok(())
}

/// The view's reads: the one running, and the queue of what each reports.
///
/// Each read is a local task on the view's thread, so it runs only while the
/// loop waits. Once the loop has applied the queue, no read reports anything
/// until the loop waits again: what a read reported before a key or a signal
/// is applied before the view acts on it, and a read the view then cancels
/// or replaces never runs again.
struct Effects {
    client: CoragridClient,
    sender: mpsc::UnboundedSender<EffectEvent>,
    receiver: mpsc::UnboundedReceiver<EffectEvent>,
    active: Option<JoinHandle<()>>,
}

impl Effects {
    fn new(client: CoragridClient) -> Self {
        // Unbounded, so that a refusal reported from inside a read never waits
        // and stays ahead of that read's result.
        let (sender, receiver) = mpsc::unbounded_channel();
        Self {
            client,
            sender,
            receiver,
            active: None,
        }
    }

    /// Starts or cancels a read, as the view asked.
    fn act(&mut self, action: AppAction) {
        handle_action(action, &self.client, &self.sender, &mut self.active);
    }

    /// Applies one event a read reported.
    fn apply(&mut self, app: &mut App, event: EffectEvent) {
        match event {
            EffectEvent::Refusal { generation, status } => app.apply_refusal(generation, status),
            EffectEvent::Done(result) => handle_effect_result(app, &mut self.active, *result),
        }
    }

    /// Applies every event the reads have reported, before the view draws,
    /// acts on an input or on a signal.
    fn drain(&mut self, app: &mut App) {
        while let Ok(event) = self.receiver.try_recv() {
            self.apply(app, event);
        }
    }
}

/// A terminal event the view acts on, after what its reads reported.
fn handle_input(app: &mut App, effects: &mut Effects, event: Event) {
    effects.drain(app);
    match event {
        Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
            effects.act(app.handle_key(key));
        }
        Event::Key(_) | Event::Resize(_, _) => {}
        Event::Mouse(mouse) => app.handle_mouse(mouse),
        Event::Paste(value) => app.handle_paste(&value),
        Event::FocusGained => app.set_terminal_focus(true),
        Event::FocusLost => app.set_terminal_focus(false),
    }
}

fn handle_effect_result(
    app: &mut App,
    active_effect: &mut Option<JoinHandle<()>>,
    result: EffectResult,
) {
    if result.generation() == app.generation {
        *active_effect = None;
    }
    app.apply(result);
}

#[cfg(unix)]
fn is_suspend_key(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('z'))
}

fn handle_action(
    action: AppAction,
    client: &CoragridClient,
    sender: &mpsc::UnboundedSender<EffectEvent>,
    active: &mut Option<JoinHandle<()>>,
) {
    match action {
        AppAction::None => {}
        AppAction::Cancel => {
            if let Some(task) = active.take() {
                task.abort();
            }
        }
        AppAction::Start(effect) => {
            if let Some(task) = active.take() {
                task.abort();
            }
            // The read reports each refusal status as its status line
            // arrives, so the view can withdraw before the read ends.
            let generation = effect.generation();
            let refusals = sender.clone();
            let client = client.observing_refusals(RefusalObserver::new(move |status| {
                let _ = refusals.send(EffectEvent::Refusal {
                    generation,
                    status: status.as_u16(),
                });
            }));
            let sender = sender.clone();
            *active = Some(tokio::task::spawn_local(async move {
                let result = effect::execute(client, *effect).await;
                let _ = sender.send(EffectEvent::Done(Box::new(result)));
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn machine_output_prevents_automatic_tui_entry() {
        let cli = Cli::try_parse_from(["cgd", "--output", "json"]).unwrap();
        assert!(!is_suitable(&cli));
    }

    #[tokio::test]
    async fn stale_result_keeps_the_newer_effect_abortable() {
        let mut app = App::new(&[], DEFAULT_TUI_SEARCH_PAGE_SIZE);
        app.generation = 2;
        let mut active_effect = Some(tokio::spawn(std::future::pending::<()>()));

        handle_effect_result(
            &mut app,
            &mut active_effect,
            EffectResult::Search {
                generation: 1,
                response: Err(crate::tui::effect::UiFailure {
                    message: "stale".to_owned(),
                    request_id: None,
                    permission_denied: false,
                    rights_restricted: false,
                    access_refused: false,
                    unauthenticated: false,
                }),
            },
        );

        assert!(active_effect.is_some());
        active_effect.take().unwrap().abort();
    }
}
