# SBTA V2 — Localhost Frame-by-Frame User QA Report

- **Checks Passed:** `27/27`
- **@2x Retina Frames Captured:** `42`
- **Walkthrough Video:** `OK` (`2,142,319` bytes)

| Check | Verdict | Evidence |
| :--- | :---: | :--- |
| `cold_boot_health` | PASS | slabBytes=150979 (<4MB), crc=f18b15a8, rss=8.5MB (<32MB) |
| `dark_obsidian_palette` | PASS | luma=31.0 |G-B|=3.92 |
| `zero_gap_8cards` | PASS | rows=[['portfolio:7', 'activity:5'], ['holdings:6', 'coins:6'], ['learning:6', 'trades:6'], ['statements:6', 'zakat:6']] |
| `dom_11class_purity_overview` | PASS | hits=[] |
| `strict_9_halal_coins` | PASS | coins=['BTC', 'PAXG', 'LINK', 'ETH', 'SOL', 'AVAX', 'LTC', 'ADA', 'NEAR'] |
| `live_sse_ticks_and_state_preservation` | PASS | tickSeq 3->6, search='link' |
| `portfolio_hover_crosshair` | PASS | tooltip shown on pointermove |
| `pause_syncs_to_backend` | PASS | backend paused=True |
| `tier3_flow_resolution_atomic` | PASS | netCap 10000000000->9750000000, dom_cap=$9,750.00, dom_hero=$10,232.60, wf_close=$10,232.60, pnl_delta=0 |
| `tier2_deposit_isolates_profit` | PASS | netCap after +$500 dep=10250000000, dom_cap=$10,250.00, dom_zk=$10,732.60, wf_close=$10,732.60, pnl_delta=0 |
| `statement_csv_pdf_real_exports` | PASS | csv=701B (BOM ok), pdf=2610B (%PDF-1.4 ok) |
| `zakat_csv_pdf_exports` | PASS | zakat_csv=213B, zakat_pdf=2204B |
| `privacy_blur_active` | PASS | filter=blur(9px) |
| `light_mode_daylight_palette` | PASS | light_luma=238.6 |
| `dom_11class_purity_light` | PASS | hits=[] |
| `dom_11class_purity_settings` | PASS | hits=[] |
| `venue_switch_syncs_ip_and_zakat` | PASS | ip_note='Monitored for Live API. You will receive an instant Telegram alert with your new IP if your address changes.' |
| `zero_gap_7cards_zakat_off` | PASS | rows=[['portfolio:7', 'activity:5'], ['holdings:6', 'coins:6'], ['learning:4', 'trades:4', 'statements:4']] |
| `steady_state_pre_backup_rss` | PASS | slab=1394320B (<4MB), rss=24.4MB (<48MB) |
| `backup_export_ok` | PASS | size=5243657B |
| `backup_fail_closed_and_roundtrip` | PASS | tamper=400, wrong_pw=400, mut=10750000000, rolled_back=10250000000 (expected 10250000000) |
| `width_no_overflow_1440` | PASS | width=1440px |
| `width_no_overflow_1280` | PASS | width=1280px |
| `width_no_overflow_1120` | PASS | width=1120px |
| `width_no_overflow_960` | PASS | width=960px |
| `concurrent_120_load_stability` | PASS | ok=120/120, slab=1482707B (<4MB), rss=76.8MB (<96MB post-4x-backup) |
| `restart_full_persistence` | PASS | netCap=10250000000, quarantined=False, restart_rss=11.5MB (<32MB) |
