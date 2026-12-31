# SBTA V2 — Localhost Frame-by-Frame User QA Report

- **Checks Passed:** `53/53`
- **@2x Retina Frames Captured:** `23`
- **Walkthrough Video:** `OK` (`1,521,393` bytes)

| Check | Verdict | Evidence |
| :--- | :---: | :--- |
| `cold_boot_health` | PASS | version=4.2.0, slabBytes=1781423 (<4MB), crc=c6d6c187, rss=50.7MB |
| `legacy_v1_cleanup_preserves_vault` | PASS | deleted obsolete gguf/cmm/infer_endpoint while preserving vault/secrets.enc |
| `startup_calibration_top_center_banner` | PASS | centerErr=0.00px, belowTopbar=True, title='Aras core calibrated and watching 9 Halal Spot pairs' |
| `dark_obsidian_palette` | PASS | luma=27.0 |G-B|=4.18 |
| `m3e_sculpted_radii_and_connected_groups` | PASS | radii=32px/24px/16px, active=999px, inactive=999px 8px 8px 999px |
| `zero_gap_8cards` | PASS | rows=[['portfolio:7', 'activity:5'], ['holdings:6', 'coins:6'], ['learning:6', 'trades:6'], ['statements:6', 'zakat:6']] |
| `data_adaptive_zero_empty_voids` | PASS | maxVoid=0.0px (<=70px), cards=['portfolio:-1px', 'activity:-1px', 'holdings:-1px', 'coins:-1px', 'learning:-1px', 'trades:-1px', 'statements:-1px', 'zakat:-1px'] |
| `dom_11class_purity_overview` | PASS | hits=[] |
| `strict_9_halal_coins` | PASS | coins=['BTC', 'PAXG', 'ETH', 'LINK', 'SOL', 'AVAX', 'LTC', 'ADA', 'NEAR'] |
| `user_name_and_live_hijri_calendar_greeting` | PASS | headline='Good evening, Tariq', greg='Thu, 31 Dec 2026', hijri='21 Rajab 1448 AH', srv_name='Tariq' |
| `secure_pause_ignores_short_click` | PASS | paused stayed False, hint='Hold for 1s to pause' |
| `secure_pause_intentional_hold_toggles` | PASS | 1.08s hold toggled paused False -> True |
| `collapsible_menus_preserve_state_across_sse_and_escape_closes` | PASS | tickSeq 7->10, preserved={'coinsAccordionOpen': True, 'watchAccordionOpen': True, 'floatingDdOpen': True}, dd_closed_esc=True |
| `specific_live_activity_and_distinct_svg_icons` | PASS | watched=9, svgBadges=10, countdown='Next 10m decision in 09:59 · Floor 1s' |
| `ten_minute_9coin_situational_decision_engine` | PASS | srv_cycle=4, verdict=BUY, countdown='Next 10m decision in 09:59 · Floor 1s'->'Next 10m decision in 09:58 · Floor 0s', 9coins_ok=True, purity_hits=[] |
| `manual_recalibrate_live_progress` | PASS | banner_visible=True, stage='Verifying Calibration · 84%' |
| `calibration_banner_auto_dismisses_despite_sse_ticks` | PASS | cal-toast-banner hidden=True after completion |
| `trades_card_single_source_of_truth` | PASS | pill='41 fills', body='December 2026 · 14 Spot fills
        
        +$482.60
    ' |
| `inplace_card_expansion_never_jumps_to_top` | PASS | learning stayed at index=4 (order=0), wells=[352, 323, 305]px, rows=[['portfolio:7', 'activity:5'], ['holdings:6', 'coins:6'], ['learning:12'], ['trades:4', 'statements:4', 'zakat:4']] |
| `card_drag_and_drop_relocation` | PASS | srv_order=['portfolio', 'activity', 'holdings', 'learning', 'coins', 'trades', 'statements', 'zakat'], clean_release=True, handle=45.0x45.0 |
| `portfolio_hover_crosshair` | PASS | tooltip shown on pointermove |
| `live_activity_expanded_10m_situational_panels` | PASS | verdict=BUY, scoreRows=9, cd='Next 10m decision in 09:56 · Protective floor check 0s' |
| `pause_syncs_to_backend` | PASS | backend paused=True |
| `tier3_flow_resolution_atomic` | PASS | netCap 10000000000->9750000000, dom_cap=$9,750.00, dom_hero=$10,232.60 |
| `tier2_deposit_isolates_profit` | PASS | netCap after +$500 dep=10250000000, dom_cap=$10,250.00 |
| `statement_csv_pdf_real_exports` | PASS | csv=701B, pdf=2610B |
| `zakat_csv_pdf_exports` | PASS | zakat_csv=213B, zakat_pdf=2204B |
| `notification_center_full_lifecycle` | PASS | items 4->0, badge_hidden=True, esc_closed=True |
| `reload_preserves_active_engine_and_cleared_notifications` | PASS | paused=False, resurrected_non_cal=[] |
| `privacy_blur_active` | PASS | filter=blur(9px) |
| `light_mode_daylight_palette` | PASS | light_luma=237.6 |
| `dom_11class_purity_light` | PASS | hits=[] |
| `dom_11class_purity_settings` | PASS | hits=[] |
| `unified_single_exchange_key_and_left_back_button` | PASS | splitBtns=0, backLeft=True, size=107x45, cardW=980 |
| `settings_escape_returns_to_overview` | PASS | Escape navigated settings -> overview |
| `zero_gap_7cards_zakat_off` | PASS | rows=[['portfolio:7', 'activity:5'], ['holdings:6', 'learning:6'], ['coins:4', 'trades:4', 'statements:4']] |
| `steady_state_pre_backup_rss` | PASS | slab=2385044B (<4MB), rss=72.2MB |
| `backup_export_ok` | PASS | size=7230141B |
| `backup_fail_closed_and_roundtrip` | PASS | tamper=400, wrong_pw=400, rolled_back=10250000000 |
| `responsive_topbar_and_toast_1440` | PASS | w=1440px, centerErr=0.01px, minTap=45px, overlaps=0 |
| `responsive_topbar_and_toast_1280` | PASS | w=1280px, centerErr=0.01px, minTap=45px, overlaps=0 |
| `responsive_topbar_and_toast_960` | PASS | w=960px, centerErr=0.01px, minTap=45px, overlaps=0 |
| `responsive_topbar_and_toast_768` | PASS | w=768px, centerErr=0.01px, minTap=45px, overlaps=0 |
| `responsive_topbar_and_toast_480` | PASS | w=480px, centerErr=0.01px, minTap=45px, overlaps=0 |
| `responsive_topbar_and_toast_390` | PASS | w=390px, centerErr=0.01px, minTap=45px, overlaps=0 |
| `responsive_topbar_and_toast_360` | PASS | w=360px, centerErr=0.01px, minTap=45px, overlaps=0 |
| `responsive_topbar_and_toast_1440` | PASS | w=1440px, centerErr=0.01px, minTap=45px, overlaps=0 |
| `concurrent_120_load_stability` | PASS | ok=120/120, slab=2384662B, rss=127.3MB |
| `updater_tamper_rejected` | PASS | manifestVerified=False |
| `updater_same_version_blocked` | PASS | updateAvailable=False, same_dl_status=400 |
| `updater_e2e_check_download_atomic_install` | PASS | ver=4.3.0, swapped_bytes=31 |
| `restart_full_persistence` | PASS | netCap=10250000000, user_name='Tariq', restart_rss=55.7MB |
| `reload_persists_name_card_order_and_reopen_cal_banner` | PASS | greet='Good evening, Tariq', order_match=True, reopen_cal=True |
