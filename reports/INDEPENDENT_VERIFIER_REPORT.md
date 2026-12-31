# SBTA V2 — Independent 15-Requirement Verification Report

- **Verdict:** `ALL PASS` (`91/91` checks passed)
- **Screenshots Saved (Verifier Frames):** `13` full-window @2x captures in `reports/verifier-frames`
- **Local PC Install Audit:** `release_sha=c38b5cbbab1e3ad9, ~/.local/bin/sbta-live=c38b5cbbab1e3ad9 (ver='sbta-live 4.2.0', rc=0), desktop_ok=True, packages=['checksums/SHA256SUMS.txt', 'linux/sbta-linux-x64.tar.gz', 'linux/sbta-v2-2.0.0-linux-x86_64.tar.gz', 'linux/sbta_4.2.0_amd64.deb', 'sbta-desktop.zip', 'sbta-linux-x64.tar.gz', 'sbta-linux-x64.tar.gz.sha256', 'sbta_4.2.0_amd64.deb', 'sbta_4.2.0_amd64.deb.sha256']`

| Req | Check | Verdict | Measured Evidence |
| :---: | :--- | :---: | :--- |
| R00 | `neg_ctrl_11class_purity` | PASS | caught 11/11 classes: ['m3_label_leak', 'auto_detected_parrot', 'pause_new_entries', 'fake_language_labels', 'unapproved_coins', 'watch_only_excluded', 'em_dash', 'legacy_brand', 'plumbing', 'snake_case', 'manual_dropdown_parrot'] |
| R00 | `neg_ctrl_contrast_known_answers` | PASS | black/white=21.00 (exp 21.00), 30%-alpha-black/white=2.11 (exp 2.11), color(srgb)=2.11 |
| R00 | `neg_ctrl_overlap_detector` | PASS | caught synthetic overlap: [('btnA', 'btnB', 12, 42)] |
| R00 | `neg_ctrl_inplace_slot_jump` | PASS | caught index-0 jump: Card 'learning' jumped slot 4 -> 0 (order=['learning', 'portfolio', 'activity', 'holdings', 'coins', 'trades', 'statements', 'zakat']) |
| R00 | `neg_ctrl_dead_void_detector` | PASS | caught >70px void: [('holdings', 120.0, 320)] |
| R00 | `neg_ctrl_bottom_right_toast_rejected` | PASS | rejected bottom-right toast: center_x=1240.0 vs vp/2=720.0 (\|dx\|=520.00px, top=920.0px, w=320.0px) |
| R00 | `neg_ctrl_10m_decision_cycle_validator` | PASS | rejected bad decision_cycle: decision_interval_secs=60 != 600 |
| R01 | `cargo_test_workspace_offline` | PASS | rc=0 in 71.5s (test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 28 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.04s \| test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.58s \| test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 10.52s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.44s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s \| test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s) |
| R01 | `release_binary_present_and_executable` | PASS | bin=./target/release/sbta-live (15,833,992 bytes) |
| R06 | `sparse_empty_zero_dead_voids_1440` | PASS | bad_voids=[] \| portfolio:h=260/void=9, activity:h=700/void=1, holdings:h=133/void=14, coins:h=360/void=1, learning:h=388/void=1, trades:h=213/void=14, statements:h=192/void=14, zakat:h=265/void=15 |
| R02 | `dom_11class_purity_sparse_empty` | PASS | hits=[] |
| R01 | `served_ui_matches_built_app_html` | PASS | disk_len=655107, served_len=655107 |
| R04 | `api_state_endpoint_live` | PASS | status=200, keys=['activity', 'apiKeyConnected', 'calibration', 'calibrationStatus', 'calibration_status', 'cardOrder', 'card_order', 'coins', 'collapsedGroups', 'collapsed_groups', 'decisionCycle', 'decision_cycle', 'engine', 'era', 'flows', 'hasLiveKey'] |
| R07 | `startup_calibration_api_status` | PASS | calibration_status={"active": false, "bars_verified": 306, "clock_offset_ms": 0, "completedAtUtc": "2026-12-31T16:18:32Z", "completed_at_utc": "2026-12-31T16:18:32Z", "detail": "Preserved 99 learned updates and 9 regime patterns; keeping 23% cash reserve and  |
| R07 | `startup_calibration_top_center_toast` | PASS | center_x=717.0 vs vp/2=720.0 (\|dx\|=3.00px, top=77.0px, w=460.0px) \| text='Calibrated Aras core calibrated and watching 9 Halal Spot pairs × Preserved 99 learned updates and 9 regime patterns; keeping 23% cash reser' |
| R07 | `startup_calibration_toast_auto_dismisses_cleanly` | PASS | auto_hidden_within_4s=True (must not starve auto-hide timer on SSE ticks) |
| R07 | `startup_calibration_logged_in_notification_center` | PASS | cal_notifs_count=1, sample=[{"body": "Preserved 99 learned updates and 9 regime patterns; keeping 23% cash reserve and 11% single-coin limit.", "category": "calibration", "created_at_utc": "2026-12-31T16:18:31Z", "created_ts_ms |
| R02 | `dark_obsidian_palette_pixels` | PASS | R=24.5 G=26.2 B=30.4 luma=27.1 (<36) \|G-B\|=4.21 (<7) |
| R02 | `dom_11class_purity_overview_dark` | PASS | hits=[] |
| R02 | `ink_contrast_ge_4_5_dark` | PASS | checked=206 text nodes, failures=0 ([]) |
| R02 | `chart_signal_contrast_ge_3_0_dark` | PASS | checked=15 chart strokes, failures=0 ([]) |
| R02 | `m3e_design_language_and_springs_restored` | PASS | rad=32px, tonalDistinct=True, segBtns=8, switch=True, themes=['light', 'dark', 'auto'], nativeDialogs=False |
| R02 | `strict_9_approved_halal_coins` | PASS | coins=['BTC', 'PAXG', 'ETH', 'LINK', 'SOL', 'AVAX', 'LTC', 'ADA', 'NEAR'] |
| R06 | `populated_adaptive_growth_and_zero_voids` | PASS | bad_voids=[], grew_vs_sparse=['portfolio:260->359', 'holdings:133->397', 'trades:213->292', 'statements:192->281'] |
| R13 | `live_activity_api_specificity` | PASS | kind=holding, watched=['ADA', 'AVAX', 'BTC', 'ETH', 'LINK', 'LTC', 'NEAR', 'PAXG', 'SOL'], next_secs=1, headline='10m Verdict BUY (LTC) and HOLD 8 other Halal coins', when='Next 10m HOLD/BUY/SELL decision in 9m 57s (fast floor check ' |
| R13 | `live_activity_distinct_svg_icons_zero_btc_default` | PASS | helperDistinct=10/10, renderedDistinctSvgs=4, systemRowsChecked=24, nonBtcWithBtcIcon=0, purityHits=[] |
| R16 | `populated_10m_decision_cycle_api_9coins` | PASS | cycle=2, portfolio=BUY, next=597s/600s, 9/9 Halal coins verified |
| R16 | `ui_10m_decision_engine_9coins_and_3checks_rendered` | PASS | probe={'found': True, 'coinsCount': 9, 'coins': ['BTC', 'PAXG', 'ETH', 'SOL', 'LINK', 'AVAX', 'LTC', 'ADA', 'NEAR'], 'hasVerdicts': True, 'hasHistoryCheck': True, 'hasMarketCheck': True, 'has10mCountdown': True} |
| R05 | `inplace_expand_zero_gap_activity` | PASS | Card 'activity' stayed in-place at index 1/7, visual_ok=True, row_gaps=[], purity_hits=[] |
| R05 | `inplace_expand_zero_gap_holdings` | PASS | Card 'holdings' stayed in-place at index 2/7, visual_ok=True, row_gaps=[], purity_hits=[] |
| R05 | `inplace_expand_zero_gap_coins` | PASS | Card 'coins' stayed in-place at index 3/7, visual_ok=True, row_gaps=[], purity_hits=[] |
| R06 | `trades_card_badge_and_body_single_source_of_truth` | PASS | pill='41 fills', body='December 2026 · 14 Spot fills                  +$482.60                         ' |
| R05 | `inplace_expand_zero_gap_learning` | PASS | Card 'learning' stayed in-place at index 4/7, visual_ok=True, row_gaps=[], purity_hits=[] |
| R05 | `inplace_expand_zero_gap_trades` | PASS | Card 'trades' stayed in-place at index 5/7, visual_ok=True, row_gaps=[], purity_hits=[] |
| R05 | `inplace_expand_zero_gap_statements` | PASS | Card 'statements' stayed in-place at index 6/7, visual_ok=True, row_gaps=[], purity_hits=[] |
| R05 | `inplace_expand_zero_gap_zakat` | PASS | Card 'zakat' stayed in-place at index 7/7, visual_ok=True, row_gaps=[], purity_hits=[] |
| R14 | `secure_pause_ignores_short_accidental_click` | PASS | 110ms click: paused False -> False (must stay False) |
| R14 | `secure_pause_activates_on_1000ms_hold` | PASS | 1180ms hold: paused False -> True |
| R12 | `collapsible_accordion_preserves_open_across_sse_ticks` | PASS | visible_accordions=11, key='watching_coins_overflow', tickSeq 23->25, still_open=True |
| R12 | `floating_dropdown_sse_preserve_escape_and_outside_close` | PASS | dd='coins-jump', sse_preserved=True, esc_closed=True, reopened=True, outside_closed=True |
| R11 | `manual_recalibrate_button_triggers_api_and_progress` | PASS | btn={'found': True, 'id': 'btn-activity-recalibrate'}, run_id 3->4, trigger=manual, stage=initializing |
| R11 | `manual_recalibrate_preserves_learned_state` | PASS | atomsMinted 16 -> 16 (never wiped) |
| R15 | `top_center_toast_alignment_1440px` | PASS | center_x=717.0 vs vp/2=720.0 (\|dx\|=3.00px, top=77.0px, w=460.0px), bottom_right_toasts=[] |
| R15 | `top_center_toast_alignment_768px` | PASS | center_x=381.0 vs vp/2=384.0 (\|dx\|=3.00px, top=77.0px, w=460.0px), bottom_right_toasts=[] |
| R15 | `top_center_toast_alignment_390px` | PASS | center_x=192.0 vs vp/2=195.0 (\|dx\|=3.00px, top=136.0px, w=360.0px), bottom_right_toasts=[] |
| R15 | `notification_dedup_in_place_occurrences` | PASS | aras_calibration rows=1, occurrences=5 |
| R15 | `notification_center_open_escape_outside_click_and_purity` | PASS | open1=True, esc_close=True, open2=True, outside_close=True, purity=[] |
| R15 | `notification_pipeline_auto_resolve` | PASS | resolved_notifications=['balance_flow:flw_pending_250', 'aras_calibration', 'engine_pause_state'] |
| R14 | `page_reload_preserves_active_engine_pause_state` | PASS | paused across reload: False -> False |
| R15 | `notification_lifecycle_read_dismiss_markall_clearall_reload` | PASS | mark_read=True, dismiss=True, mark_all_ui=True/True, clear_all_ui=True, post_reload_undismissed=0 ([]) |
| R10 | `unified_exchange_key_ui_and_auto_detect_backend` | PASS | venueSelectors=0, splitBtns=[], keyInputs=['inp-binance-key', 'inp-binance-secret'], api_status=400, no_venue_err=True, purity=[] |
| R04 | `profile_name_and_live_gregorian_hijri_greeting` | PASS | input={'found': True, 'id': 'inp-user-name', 'clickedSave': True}, greet={'hasSalutation': True, 'hasGregorian': True, 'hasHijri': True}, api_hijri='21 Rajab 1448 AH' |
| R04 | `profile_name_persists_across_reload` | PASS | persisted_on_reload=True |
| R09 | `card_drag_handle_hit_target_ge_44` | PASS | min_handle_hit=45.0px across 8 cards |
| R09 | `card_drag_reorders_without_accidental_expansion` | PASS | method=pointer_mouse, holdings moved 2->0, exp_click=False, exp_drag=False, stuck_dragging=False, order=['holdings', 'portfolio', 'activity', 'coins', 'learning', 'trades', 'statements', 'zakat'] |
| R09 | `card_drag_order_persists_across_reload` | PASS | reloaded_order=['holdings', 'portfolio', 'activity', 'coins', 'learning', 'trades', 'statements', 'zakat'] |
| R03 | `overview_layout_pill_hitareas_dark_390px` | PASS | scrollW=384/390, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_dark_390px` | PASS | back={'found': True, 'left': 20, 'top': 18, 'right': 127.0625, 'bottom': 63, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `overview_layout_pill_hitareas_dark_768px` | PASS | scrollW=762/768, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_dark_768px` | PASS | back={'found': True, 'left': 31, 'top': 17, 'right': 138.0625, 'bottom': 62, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `overview_layout_pill_hitareas_dark_960px` | PASS | scrollW=954/960, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_dark_960px` | PASS | back={'found': True, 'left': 31, 'top': 17, 'right': 138.0625, 'bottom': 62, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `overview_layout_pill_hitareas_dark_1280px` | PASS | scrollW=1274/1280, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_dark_1280px` | PASS | back={'found': True, 'left': 31, 'top': 17, 'right': 138.0625, 'bottom': 62, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `overview_layout_pill_hitareas_dark_1440px` | PASS | scrollW=1434/1440, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_dark_1440px` | PASS | back={'found': True, 'left': 31, 'top': 17, 'right': 138.0625, 'bottom': 62, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `light_daylight_palette_pixels` | PASS | R=236.3 G=239.0 B=244.6 luma=239.9 (>215) |
| R02 | `dom_11class_purity_overview_light` | PASS | hits=[] |
| R02 | `ink_contrast_ge_4_5_light` | PASS | checked=225 text nodes, failures=0 ([]) |
| R02 | `chart_signal_contrast_ge_3_0_light` | PASS | checked=15 chart strokes, failures=0 ([]) |
| R03 | `overview_layout_pill_hitareas_light_390px` | PASS | scrollW=384/390, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_light_390px` | PASS | back={'found': True, 'left': 20, 'top': 18, 'right': 127.0625, 'bottom': 63, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `overview_layout_pill_hitareas_light_768px` | PASS | scrollW=762/768, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_light_768px` | PASS | back={'found': True, 'left': 31, 'top': 17, 'right': 138.0625, 'bottom': 62, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `overview_layout_pill_hitareas_light_960px` | PASS | scrollW=954/960, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_light_960px` | PASS | back={'found': True, 'left': 31, 'top': 17, 'right': 138.0625, 'bottom': 62, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `overview_layout_pill_hitareas_light_1280px` | PASS | scrollW=1274/1280, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_light_1280px` | PASS | back={'found': True, 'left': 31, 'top': 17, 'right': 138.0625, 'bottom': 62, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R02 | `overview_layout_pill_hitareas_light_1440px` | PASS | scrollW=1434/1440, topOverflow=False, overlaps=[], oob=[], smallHits(<44px)=[], purity=[] |
| R08 | `settings_floating_back_nav_light_1440px` | PASS | back={'found': True, 'left': 31, 'top': 17, 'right': 138.0625, 'bottom': 62, 'hitW': 107.0625, 'hitH': 45, 'onLeftSide': True, 'docOverflow': False}, navigated_back=True |
| R08 | `settings_escape_key_returns_to_overview` | PASS | esc_returned_to_overview=True |
| R04 | `server_restart_persists_profile_name_and_greeting` | PASS | api_user_name='Tariq', dom_greeting_user=True |
| R09 | `server_restart_persists_custom_card_order` | PASS | order_after_restart=['holdings', 'portfolio', 'activity', 'coins', 'learning', 'trades', 'statements', 'zakat'] |
| R07 | `session_reopen_after_restart_runs_calibration` | PASS | reopen_calibration={"active": false, "bars_verified": 891, "clock_offset_ms": 0, "completedAtUtc": "2026-12-31T16:19:17Z", "completed_at_utc": "2026-12-31T16:19:17Z", "detail": "Preserved 684 learned updates and 18 regi |
| R16 | `live_public_sbta_live_9coin_10m_decision_cycle` | PASS | bin=~/.local/bin/sbta-live \| cycle=2, portfolio=HOLD, next=600s/600s, 9/9 Halal coins verified |
| R16 | `live_public_10m_countdown_ticks_and_9_live_prices_and_microstructure` | PASS | next_decision_in_secs 600 -> 598, live_positive_prices=9/9, micro_wired=True |
| R03 | `native_window_allows_mobile_360px_resize` | PASS | window.rs min_inner_size width=360.0px (required <= 360.0px) |
| R15 | `improving_aras_intelligence_core_doc_audit` | PASS | bytes=38652, lines=244, em_dashes=0, missing_topics=[] |
| R16 | `situational_honesty_non_paralysis_and_ambiguous_order_halt_guards` | PASS | no_btc_fallback=True, no_fake_90d=True, no_fake_1000_eq=True, awaits_copy=True, halted_unknown_state_guard=True, realistic_buy_sell_test=True |
| R16 | `windows_installer_iss_release_yml_v420_and_webview2_context_ready` | PASS | cargo_v420=True, iss_v420_ok=True, release_yml_ok=True, webview2_WebContext=True, notes_purity=[] |
| R16 | `local_pc_sbta_live_binary_and_packages_installed_and_runnable` | PASS | release_sha=c38b5cbbab1e3ad9, ~/.local/bin/sbta-live=c38b5cbbab1e3ad9 (ver='sbta-live 4.2.0', rc=0), desktop_ok=True, packages=['checksums/SHA256SUMS.txt', 'linux/sbta-linux-x64.tar.gz', 'linux/sbta-v2-2.0.0-linux-x86_64.tar.gz', 'linux/sbta_4.2.0_amd64.deb', 'sbta-desktop.zip', 'sbta-linux-x64.tar.gz', 'sbta-linux-x64.tar.gz.sha256', 'sbta_4.2.0_amd64.deb', 'sbta_4.2.0_amd64.deb.sha256'] |
