// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::ui::settings::*;

impl SettingsView {
    pub(crate) fn render_ai_auth(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // The badge reflects the encrypted token file, not a stale settings slot.
        let signed_in = cursor_auth::has_session();
        let rows = vec![
            // Status badge + sign-in + refresh: three wide items, so the action bar gets its own
            // full-width sub-row below the label and wraps instead of overlapping it.
            setting_row_stack(
                t,
                Some("\u{E99A}"),
                loc::t("AiUsageCursorAccountLabel"),
                loc::t("SettingDescAiUsageCursorAccount"),
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(badge(t, self.ai_status.clone(), signed_in))
                    .child(button(
                        "btn-cursor-auth",
                        t,
                        if signed_in {
                            loc::t("AiUsageCursorSignOut")
                        } else {
                            loc::t("AiUsageCursorSignIn")
                        },
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            if cursor_auth::has_session() {
                                let _ = cursor_auth::sign_out();
                                this.settings.extra.remove("CursorAuthToken");
                                this.ai_status = loc::t("AiCursorNotSignedIn");
                                this.save_settings(cx);
                                return;
                            }
                            let start = cursor_auth::sign_in_start();
                            pins::launch(start.login_url);
                            this.ai_status = loc::t("AiUsageCursorWaiting");
                            cx.notify();
                            // `sign_in_start` stores the pending PKCE challenge;
                            // `sign_in_finish` polls it on the background executor.
                            cx.spawn(async move |this, cx| {
                                let ok = cx
                                    .background_executor()
                                    .spawn(async { cursor_auth::sign_in_finish() })
                                    .await;
                                let _ = this.update(cx, |view, cx| {
                                    if ok && cursor_auth::has_session() {
                                        view.settings.extra.remove("CursorAuthToken");
                                        view.ai_status = loc::t("AiCursorSignedIn");
                                        view.save_settings(cx);
                                    } else {
                                        view.ai_status = loc::t("AiUsageCursorSignInTimedOut");
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        }),
                    ))
                    .child(button(
                        "btn-cursor-status-refresh",
                        t,
                        loc::t("AiUsageRefresh"),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.ai_status = if cursor_auth::has_session() {
                                loc::t("AiCursorSignedIn")
                            } else {
                                loc::t("AiCursorNotSignedIn")
                            };
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element(),
        ];
        // Per-provider CLI account rows were removed; only the Cursor PKCE row stays.
        rows
    }
}
