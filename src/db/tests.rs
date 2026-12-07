//! Runs every query against a real SQLite database, so SQL typos and schema
//! mismatches fail here instead of in Discord.

use poise::serenity_prelude::{ChannelId, GuildId, MessageId, RoleId, UserId};
use sqlx::SqlitePool;

use super::config::Setting;
use super::*;

async fn test_pool() -> SqlitePool {
    // A named in-memory database shared by the pool's connections; nothing touches disk.
    let name = format!("aperture-test-{}", fastrand::u64(..));
    connect(&format!("sqlite:file:{name}?mode=memory&cache=shared"))
        .await
        .expect("test database")
}

const G: GuildId = GuildId::new(1);
const A: UserId = UserId::new(10);
const B: UserId = UserId::new(11);

#[tokio::test]
async fn config_round_trip() {
    let pool = test_pool().await;
    let defaults = config::load(&pool, G).await.unwrap();
    assert_eq!(defaults.currency_name, "coins");
    assert_eq!(defaults.starboard_emoji, "⭐");

    config::set(&pool, G, Setting::Currency("gems".into()))
        .await
        .unwrap();
    config::set(&pool, G, Setting::RaidLevel(2)).await.unwrap();
    config::set(&pool, G, Setting::WelcomeMessage(Some("hi {user}".into())))
        .await
        .unwrap();
    config::set(&pool, G, Setting::VoicePoints(false))
        .await
        .unwrap();
    assert!(config::add_blocked_word(&pool, G, "darn").await.unwrap());
    assert!(!config::add_blocked_word(&pool, G, "darn").await.unwrap());

    let loaded = config::load(&pool, G).await.unwrap();
    assert_eq!(loaded.currency_name, "gems");
    assert_eq!(loaded.raid_level, 2);
    assert_eq!(loaded.welcome_message.as_deref(), Some("hi {user}"));
    assert!(!loaded.voice_points);
    assert_eq!(loaded.blocked_words, vec!["darn".to_string()]);
    assert!(config::remove_blocked_word(&pool, G, "darn").await.unwrap());
}

#[tokio::test]
async fn cases_and_warnings() {
    let pool = test_pool().await;
    let new = |action| moderation::NewCase {
        guild_id: G,
        action,
        user_id: A,
        moderator_id: B,
        reason: Some("test"),
        duration_secs: None,
    };
    let first = moderation::create_case(&pool, new("warn")).await.unwrap();
    let second = moderation::create_case(&pool, new("warn")).await.unwrap();
    moderation::create_case(&pool, new("note")).await.unwrap();
    assert_eq!((first.case_id, second.case_id), (1, 2));

    assert_eq!(
        moderation::count_active_warnings(&pool, G, A, 0)
            .await
            .unwrap(),
        2
    );
    let future = crate::util::now() + 10;
    assert_eq!(
        moderation::count_active_warnings(&pool, G, A, future)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        moderation::active_warnings(&pool, G, A, 0)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        moderation::cases_for_user(&pool, G, A).await.unwrap().len(),
        3
    );
    let recent = moderation::recent_cases(&pool, G, 2).await.unwrap();
    assert_eq!(
        recent.iter().map(|c| c.case_id).collect::<Vec<_>>(),
        vec![3, 2]
    );
    assert_eq!(moderation::count_cases(&pool, G, 0).await.unwrap(), (3, 3));
    assert_eq!(
        moderation::count_cases(&pool, G, future).await.unwrap(),
        (3, 0)
    );
    assert_eq!(
        moderation::count_cases(&pool, GuildId::new(2), 0)
            .await
            .unwrap(),
        (0, 0)
    );
    assert!(moderation::update_reason(&pool, G, 1, "new").await.unwrap());
    assert_eq!(
        moderation::get_case(&pool, G, 1)
            .await
            .unwrap()
            .unwrap()
            .reason
            .as_deref(),
        Some("new")
    );
    assert_eq!(moderation::clear_warnings(&pool, G, A).await.unwrap(), 2);
    assert!(moderation::delete_case(&pool, G, 3).await.unwrap());

    moderation::add_temp_ban(&pool, G, A, 0).await.unwrap();
    assert_eq!(
        moderation::expired_temp_bans(&pool, 5).await.unwrap().len(),
        1
    );
    moderation::remove_temp_ban(&pool, G, A).await.unwrap();

    let rule = moderation::Escalation {
        warnings: 3,
        action: "timeout".into(),
        duration_secs: Some(60),
    };
    moderation::set_escalation(&pool, G, &rule).await.unwrap();
    assert!(
        moderation::escalation_for(&pool, G, 3)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(moderation::escalations(&pool, G).await.unwrap().len(), 1);
    assert!(moderation::remove_escalation(&pool, G, 3).await.unwrap());

    moderation::create_case(&pool, new("ban")).await.unwrap();
    assert_eq!(
        moderation::latest_ban_reason(&pool, G, A)
            .await
            .unwrap()
            .as_deref(),
        Some("test")
    );
    moderation::set_appeal_status(&pool, G, A, "pending")
        .await
        .unwrap();
    assert_eq!(
        moderation::appeal_status(&pool, G, A)
            .await
            .unwrap()
            .as_deref(),
        Some("pending")
    );
}

#[tokio::test]
async fn economy_and_bank() {
    let pool = test_pool().await;
    assert_eq!(members::add_balance(&pool, G, A, 500).await.unwrap(), 500);
    assert_eq!(
        members::transfer(&pool, G, A, B, 200).await.unwrap(),
        Some(300)
    );
    assert_eq!(members::transfer(&pool, G, A, B, 9999).await.unwrap(), None);
    assert_eq!(
        members::try_spend(&pool, G, A, 100).await.unwrap(),
        Some(200)
    );
    assert_eq!(members::try_spend(&pool, G, A, 1000).await.unwrap(), None);

    let now = 1_000_000;
    assert_eq!(
        members::deposit(&pool, G, A, 200, now).await.unwrap(),
        Some((0, 200))
    );
    assert_eq!(members::deposit(&pool, G, A, 1, now).await.unwrap(), None);
    // Two days later: 1% of 200 = 2 per day.
    assert_eq!(
        members::accrue_interest(&pool, G, A, now + 2 * 86_400)
            .await
            .unwrap(),
        4
    );
    assert_eq!(
        members::accrue_interest(&pool, G, A, now + 2 * 86_400)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        members::withdraw(&pool, G, A, 104).await.unwrap(),
        Some((104, 100))
    );
    assert_eq!(members::withdraw(&pool, G, A, 101).await.unwrap(), None);

    assert!(
        members::claim_daily(&pool, G, A, 100, 1, now, None)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        members::claim_daily(&pool, G, A, 100, 1, now, None)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        members::claim_work(&pool, G, A, 50, now, None)
            .await
            .unwrap()
            .is_some()
    );

    assert_eq!(members::add_points(&pool, G, A, 150).await.unwrap(), 150);
    members::set_points(&pool, G, B, 50).await.unwrap();
    members::set_balance(&pool, G, B, 1).await.unwrap();
    assert!(members::extend_boost(&pool, G, A, 60, now).await.unwrap() >= now + 60);

    let row = members::get(&pool, G, A).await.unwrap();
    assert_eq!(row.bank, 100);
    assert_eq!(
        members::rank(&pool, G, A, members::Board::Points)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        members::rank(&pool, G, B, members::Board::Coins)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        members::top(&pool, G, members::Board::Coins, 10)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn shop_purchases_and_items() {
    let pool = test_pool().await;
    let item = shop::NewItem {
        name: "Lootbox",
        description: None,
        price: 100,
        role_id: None,
        stock: Some(1),
        effect: Some("lootbox"),
        effect_value: Some(500),
    };
    assert!(shop::add(&pool, G, item).await.unwrap());
    let found = shop::find(&pool, G, "lootbox").await.unwrap().unwrap();
    assert_eq!(found.effect.as_deref(), Some("lootbox"));
    assert_eq!(shop::list(&pool, G).await.unwrap().len(), 1);
    assert_eq!(shop::search(&pool, G, "loot").await.unwrap().len(), 1);

    assert!(matches!(
        shop::purchase(&pool, G, A, &found).await.unwrap(),
        shop::Purchase::NotEnough
    ));
    members::add_balance(&pool, G, A, 300).await.unwrap();
    assert!(matches!(
        shop::purchase(&pool, G, A, &found).await.unwrap(),
        shop::Purchase::Bought { balance: 200 }
    ));
    assert!(matches!(
        shop::purchase(&pool, G, A, &found).await.unwrap(),
        shop::Purchase::SoldOut
    ));
    assert_eq!(shop::inventory(&pool, G, A).await.unwrap().len(), 1);
    assert_eq!(
        shop::search_inventory(&pool, G, A, "box")
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(shop::consume(&pool, G, A, found.item_id).await.unwrap());
    assert!(!shop::consume(&pool, G, A, found.item_id).await.unwrap());
    shop::refund(&pool, G, A, &found).await.unwrap();
    shop::remove(&pool, G, found.item_id).await.unwrap();
}

#[tokio::test]
async fn levels_and_community() {
    let pool = test_pool().await;
    let role = RoleId::new(5);
    levels::set_level_role(&pool, G, 3, role).await.unwrap();
    assert_eq!(levels::roles_up_to(&pool, G, 5).await.unwrap(), vec![5]);
    assert_eq!(levels::level_roles(&pool, G).await.unwrap().len(), 1);
    assert!(levels::remove_level_role(&pool, G, 3).await.unwrap());

    let channel = ChannelId::new(20);
    assert_eq!(community::next_ticket_number(&pool, G).await.unwrap(), 1);
    community::create_ticket(&pool, G, channel, 1, A)
        .await
        .unwrap();
    assert!(
        community::open_ticket_for(&pool, G, A)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        community::ticket_in(&pool, channel)
            .await
            .unwrap()
            .is_some()
    );
    community::close_ticket(&pool, channel).await.unwrap();
    assert!(
        community::ticket_in(&pool, channel)
            .await
            .unwrap()
            .is_none()
    );

    let panel = community::create_panel(&pool, G, channel, "Colours", None, true)
        .await
        .unwrap();
    community::set_panel_message(&pool, panel, MessageId::new(30))
        .await
        .unwrap();
    community::add_panel_role(&pool, panel, role, "Red", Some("🔴"))
        .await
        .unwrap();
    community::add_panel_role(&pool, panel, RoleId::new(6), "Blue", None)
        .await
        .unwrap();
    assert_eq!(community::panel_roles(&pool, panel).await.unwrap().len(), 2);
    assert!(
        community::get_panel(&pool, G, panel)
            .await
            .unwrap()
            .unwrap()
            .exclusive
    );
    assert_eq!(community::list_panels(&pool, G).await.unwrap().len(), 1);
    assert!(
        community::remove_panel_role(&pool, panel, role)
            .await
            .unwrap()
    );
    community::delete_panel(&pool, panel).await.unwrap();

    let giveaway = community::create_giveaway(
        &pool,
        community::NewGiveaway {
            guild_id: G,
            channel_id: channel,
            host_id: A,
            prize: "Nitro",
            description: None,
            winners: 1,
            ends_at: 0,
        },
    )
    .await
    .unwrap();
    community::set_giveaway_message(&pool, giveaway, MessageId::new(31))
        .await
        .unwrap();
    assert!(community::toggle_entry(&pool, giveaway, B).await.unwrap());
    assert!(!community::toggle_entry(&pool, giveaway, B).await.unwrap());
    community::toggle_entry(&pool, giveaway, A).await.unwrap();
    assert_eq!(community::entries(&pool, giveaway).await.unwrap(), vec![10]);
    assert_eq!(community::due_giveaways(&pool, 5).await.unwrap().len(), 1);
    community::end_giveaway_now(&pool, giveaway).await.unwrap();
    community::finish_giveaway(&pool, giveaway).await.unwrap();
    assert!(
        community::get_giveaway(&pool, giveaway)
            .await
            .unwrap()
            .unwrap()
            .ended
    );
    assert_eq!(community::guild_giveaways(&pool, G).await.unwrap().len(), 1);

    let source = MessageId::new(40);
    community::set_starred(&pool, G, source, MessageId::new(41))
        .await
        .unwrap();
    assert_eq!(
        community::starred(&pool, G, source).await.unwrap(),
        Some(41)
    );
    community::unstar(&pool, G, source).await.unwrap();
}

#[tokio::test]
async fn utility_features() {
    let pool = test_pool().await;
    let channel = ChannelId::new(20);
    let id = utility::add_reminder(&pool, A, channel, "stretch", false, 0)
        .await
        .unwrap();
    utility::add_reminder(&pool, A, channel, "later", true, i64::MAX)
        .await
        .unwrap();
    assert_eq!(utility::user_reminders(&pool, A).await.unwrap().len(), 2);
    let due = utility::take_due_reminders(&pool, 5).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].reminder_id, id);
    assert!(!utility::cancel_reminder(&pool, A, id).await.unwrap());

    let template = utility::Template {
        name: "Rules".into(),
        body: "Be nice".into(),
        ..Default::default()
    };
    utility::save_template(&pool, G, &template).await.unwrap();
    assert!(
        utility::get_template(&pool, G, "rules")
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(utility::list_templates(&pool, G).await.unwrap().len(), 1);
    assert!(utility::delete_template(&pool, G, "RULES").await.unwrap());

    let countdown = utility::create_countdown(&pool, G, channel, "Launch", Some("Go!"), 0)
        .await
        .unwrap();
    utility::set_countdown_message(&pool, countdown, MessageId::new(50))
        .await
        .unwrap();
    assert_eq!(
        utility::take_due_countdowns(&pool, 5).await.unwrap().len(),
        1
    );
    assert!(
        utility::take_due_countdowns(&pool, 5)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn engagement_features() {
    let pool = test_pool().await;
    let channel = ChannelId::new(20);

    engagement::set_game(&pool, G, channel, "wordchain")
        .await
        .unwrap();
    let game = engagement::game_in(&pool, channel).await.unwrap().unwrap();
    assert_eq!((game.kind.as_str(), game.count), ("wordchain", 0));
    assert!(
        engagement::advance_game(&pool, channel, 0, A, Some("apple"))
            .await
            .unwrap()
    );
    assert!(
        !engagement::advance_game(&pool, channel, 0, B, Some("egg"))
            .await
            .unwrap()
    );
    assert!(
        engagement::word_used(&pool, channel, "apple")
            .await
            .unwrap()
    );
    engagement::reset_game(&pool, channel).await.unwrap();
    assert!(
        !engagement::word_used(&pool, channel, "apple")
            .await
            .unwrap()
    );
    let game = engagement::game_in(&pool, channel).await.unwrap().unwrap();
    assert_eq!((game.count, game.high_score), (0, 1));
    assert_eq!(engagement::guild_games(&pool, G).await.unwrap().len(), 1);
    assert_eq!(
        config::load(&pool, G).await.unwrap().game_channels,
        vec![20]
    );
    assert!(engagement::remove_game(&pool, channel).await.unwrap());

    engagement::set_birthday(&pool, G, A, 12, 3).await.unwrap();
    assert_eq!(
        engagement::birthdays_on(&pool, G, 12, 3).await.unwrap(),
        vec![10]
    );
    assert_eq!(engagement::birthdays(&pool, G).await.unwrap().len(), 1);
    assert!(engagement::remove_birthday(&pool, G, A).await.unwrap());

    let options = vec!["Pizza".to_string(), "Tacos".to_string()];
    let poll = engagement::create_poll(&pool, G, channel, A, "Lunch?", &options, 0)
        .await
        .unwrap();
    engagement::set_poll_message(&pool, poll, MessageId::new(60))
        .await
        .unwrap();
    assert_eq!(engagement::vote(&pool, poll, A, 1).await.unwrap(), Some(1));
    assert_eq!(engagement::vote(&pool, poll, B, 1).await.unwrap(), Some(1));
    assert_eq!(engagement::vote(&pool, poll, B, 1).await.unwrap(), None);
    assert_eq!(engagement::tally(&pool, poll, 2).await.unwrap(), vec![0, 1]);
    let loaded = engagement::get_poll(&pool, poll).await.unwrap().unwrap();
    assert_eq!(loaded.option_list(), vec!["Pizza", "Tacos"]);
    assert_eq!(engagement::take_due_polls(&pool, 5).await.unwrap().len(), 1);
    assert!(
        engagement::take_due_polls(&pool, 5)
            .await
            .unwrap()
            .is_empty()
    );

    let idea = engagement::create_suggestion(&pool, G, channel, A, "More emojis")
        .await
        .unwrap();
    engagement::set_suggestion_message(&pool, idea, MessageId::new(61))
        .await
        .unwrap();
    assert_eq!(
        engagement::suggestion_vote(&pool, idea, A, true)
            .await
            .unwrap(),
        Some(true)
    );
    assert_eq!(
        engagement::suggestion_vote(&pool, idea, B, false)
            .await
            .unwrap(),
        Some(false)
    );
    assert_eq!(
        engagement::suggestion_votes(&pool, idea).await.unwrap(),
        (1, 1)
    );
    engagement::set_suggestion_status(&pool, idea, "approved", Some("Soon"))
        .await
        .unwrap();
    let found = engagement::get_suggestion(&pool, idea)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.status, "approved");
}

#[tokio::test]
async fn server_tools_and_trading() {
    let pool = test_pool().await;
    let channel = ChannelId::new(20);

    let responder = config::AutoResponder {
        trigger: "ip".into(),
        mode: "contains".into(),
        response: "play.example.com".into(),
    };
    config::set_autoresponder(&pool, G, &responder)
        .await
        .unwrap();
    assert_eq!(
        config::load(&pool, G).await.unwrap().autoresponders.len(),
        1
    );
    assert!(config::remove_autoresponder(&pool, G, "IP").await.unwrap());
    config::set(&pool, G, Setting::BirthdayChannel(Some(5)))
        .await
        .unwrap();
    assert_eq!(config::birthday_guilds(&pool).await.unwrap(), vec![1]);

    let schedule = server::add_schedule(&pool, G, channel, "Rules", 3600, 1000)
        .await
        .unwrap();
    let due = server::take_due_schedules(&pool, 1000 + 7200 + 5)
        .await
        .unwrap();
    assert_eq!(due.len(), 1);
    // Skips missed runs and lands on the next one in the future.
    assert_eq!(due[0].next_run, 1000 + 3 * 3600);
    assert_eq!(server::guild_schedules(&pool, G).await.unwrap().len(), 1);
    assert!(server::remove_schedule(&pool, G, schedule).await.unwrap());

    server::add_temp_voice(&pool, G, channel, A).await.unwrap();
    assert_eq!(
        server::temp_voice_owner(&pool, channel).await.unwrap(),
        Some(10)
    );
    server::set_temp_voice_owner(&pool, channel, B)
        .await
        .unwrap();
    assert_eq!(
        server::temp_voice_owner(&pool, channel).await.unwrap(),
        Some(11)
    );
    server::remove_temp_voice(&pool, channel).await.unwrap();

    server::add_stat_channel(&pool, G, channel, "members", "Members: {value}")
        .await
        .unwrap();
    server::set_stat_value(&pool, channel, "12").await.unwrap();
    assert_eq!(
        server::stat_channels(&pool).await.unwrap()[0]
            .last_value
            .as_deref(),
        Some("12")
    );
    assert_eq!(
        server::guild_stat_channels(&pool, G).await.unwrap().len(),
        1
    );
    assert!(
        server::remove_stat_channel(&pool, G, channel)
            .await
            .unwrap()
    );

    // Trading: A gives 100 coins for one of B's items.
    shop::add(
        &pool,
        G,
        shop::NewItem {
            name: "Gem",
            description: None,
            price: 10,
            role_id: None,
            stock: None,
            effect: None,
            effect_value: None,
        },
    )
    .await
    .unwrap();
    let gem = shop::find(&pool, G, "gem").await.unwrap().unwrap();
    members::add_balance(&pool, G, A, 100).await.unwrap();
    members::add_balance(&pool, G, B, 10).await.unwrap();
    let give = shop::Offer {
        coins: 100,
        item: None,
    };
    let want = shop::Offer {
        coins: 0,
        item: Some((gem.item_id, 1)),
    };
    assert!(matches!(
        shop::trade(&pool, G, (A, &give), (B, &want)).await.unwrap(),
        shop::TradeResult::Short(id) if id == B
    ));
    assert_eq!(members::get(&pool, G, A).await.unwrap().balance, 100);
    shop::purchase(&pool, G, B, &gem).await.unwrap();
    assert!(matches!(
        shop::trade(&pool, G, (A, &give), (B, &want)).await.unwrap(),
        shop::TradeResult::Done
    ));
    assert_eq!(members::get(&pool, G, B).await.unwrap().balance, 100);
    assert_eq!(
        shop::inventory(&pool, G, A).await.unwrap(),
        vec![("Gem".to_string(), 1)]
    );

    members::set_job(&pool, G, A, "barista").await.unwrap();
    members::claim_work(&pool, G, A, 10, 5, None).await.unwrap();
    let row = members::get(&pool, G, A).await.unwrap();
    assert_eq!((row.job.as_deref(), row.shifts), (Some("barista"), 1));
    assert_eq!(members::total_coins(&pool, G).await.unwrap(), 110);

    moderation::create_case(
        &pool,
        moderation::NewCase {
            guild_id: G,
            action: "warn",
            user_id: A,
            moderator_id: B,
            reason: None,
            duration_secs: None,
        },
    )
    .await
    .unwrap();
    let stats = moderation::moderator_stats(&pool, G, 0).await.unwrap();
    assert_eq!(stats, vec![(11, "warn".to_string(), 1)]);
}

#[tokio::test]
async fn afk_round_trip() {
    let pool = test_pool().await;
    presence::set_afk(&pool, G, A, "Lunch").await.unwrap();
    presence::set_afk(&pool, G, A, "Dinner").await.unwrap();
    let all = presence::all_afk(&pool).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].reason, "Dinner");
    let cleared = presence::clear_afk(&pool, G, A).await.unwrap();
    assert_eq!(cleared.map(|a| a.reason), Some("Dinner".to_string()));
    assert!(presence::clear_afk(&pool, G, A).await.unwrap().is_none());
}

#[tokio::test]
async fn sticky_round_trip() {
    let pool = test_pool().await;
    let channel = ChannelId::new(500);
    presence::set_sticky(&pool, G, channel, "Read the rules")
        .await
        .unwrap();
    presence::set_sticky_message(&pool, channel, MessageId::new(42))
        .await
        .unwrap();
    let sticky = presence::get_sticky(&pool, channel).await.unwrap().unwrap();
    assert_eq!(sticky.content, "Read the rules");
    assert_eq!(sticky.last_message, Some(42));

    presence::set_sticky(&pool, G, channel, "New text")
        .await
        .unwrap();
    let sticky = presence::get_sticky(&pool, channel).await.unwrap().unwrap();
    assert_eq!(sticky.content, "New text");
    assert_eq!(
        sticky.last_message,
        Some(42),
        "the old copy is still tracked"
    );

    assert_eq!(presence::sticky_channels(&pool).await.unwrap(), vec![500]);
    assert_eq!(presence::guild_stickies(&pool, G).await.unwrap().len(), 1);
    assert!(
        presence::remove_sticky(&pool, GuildId::new(2), channel)
            .await
            .unwrap()
            .is_none(),
        "another server can't remove it"
    );
    assert!(
        presence::remove_sticky(&pool, G, channel)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        presence::get_sticky(&pool, channel)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn highlights_round_trip() {
    let pool = test_pool().await;
    assert!(presence::add_highlight(&pool, G, A, "rust").await.unwrap());
    assert!(!presence::add_highlight(&pool, G, A, "rust").await.unwrap());
    assert!(presence::add_highlight(&pool, G, A, "boba").await.unwrap());
    assert!(presence::add_highlight(&pool, G, B, "rust").await.unwrap());
    assert_eq!(
        presence::user_highlights(&pool, G, A).await.unwrap(),
        vec!["boba".to_string(), "rust".to_string()]
    );
    assert_eq!(presence::guild_highlights(&pool, G).await.unwrap().len(), 3);
    assert!(
        presence::remove_highlight(&pool, G, A, "boba")
            .await
            .unwrap()
    );
    assert!(
        !presence::remove_highlight(&pool, G, A, "boba")
            .await
            .unwrap()
    );
    assert_eq!(presence::clear_highlights(&pool, G, A).await.unwrap(), 1);
    assert_eq!(presence::guild_highlights(&pool, G).await.unwrap().len(), 1);
}

#[tokio::test]
async fn member_log_and_levelup_settings() {
    let pool = test_pool().await;
    config::set(&pool, G, Setting::MemberLog(Some(77)))
        .await
        .unwrap();
    config::set(
        &pool,
        G,
        Setting::LevelupMessage(Some("GG {user}, level {level}!".into())),
    )
    .await
    .unwrap();
    let loaded = config::load(&pool, G).await.unwrap();
    assert_eq!(loaded.member_log_channel, Some(77));
    assert_eq!(
        loaded.levelup_message.as_deref(),
        Some("GG {user}, level {level}!")
    );
}

#[tokio::test]
async fn duel_records() {
    use duels::Outcome;
    let pool = test_pool().await;
    duels::record(&pool, G, A, "tictactoe", Outcome::Win)
        .await
        .unwrap();
    duels::record(&pool, G, A, "tictactoe", Outcome::Win)
        .await
        .unwrap();
    duels::record(&pool, G, A, "tictactoe", Outcome::Draw)
        .await
        .unwrap();
    duels::record(&pool, G, A, "connect4", Outcome::Loss)
        .await
        .unwrap();
    duels::record(&pool, G, B, "connect4", Outcome::Win)
        .await
        .unwrap();

    let records = duels::records(&pool, G, A).await.unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].game, "connect4");
    assert_eq!((records[0].wins, records[0].losses), (0, 1));
    assert_eq!(records[1].game, "tictactoe");
    assert_eq!(
        (records[1].wins, records[1].losses, records[1].draws),
        (2, 0, 1)
    );
    assert!(
        duels::records(&pool, GuildId::new(2), A)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn rpg_characters_and_items() {
    let pool = test_pool().await;
    assert!(rpg::get(&pool, G, A).await.unwrap().is_none());
    assert!(
        rpg::create(&pool, G, A, "warrior", 140, 12, 1000, &[("potion", 3)])
            .await
            .unwrap()
    );
    assert!(
        !rpg::create(&pool, G, A, "mage", 100, 12, 1000, &[("potion", 3)])
            .await
            .unwrap()
    );
    let mut c = rpg::get(&pool, G, A).await.unwrap().unwrap();
    assert_eq!(
        (c.class.as_str(), c.level, c.hp, c.zone),
        ("warrior", 1, 140, 0)
    );
    assert_eq!(rpg::count(&pool, G, A, "potion").await.unwrap(), 3);

    c.level = 4;
    c.xp = 55;
    c.weapon = Some("rusty_blade".into());
    c.quest_target = Some("rat".into());
    c.quest_goal = 4;
    rpg::save(&pool, G, A, &c).await.unwrap();
    assert_eq!(rpg::get(&pool, G, A).await.unwrap().unwrap(), c);

    // Taking items: partial, exact (removes the row), and too many.
    assert!(rpg::take_item(&pool, G, A, "potion", 1).await.unwrap());
    assert!(!rpg::take_item(&pool, G, A, "potion", 5).await.unwrap());
    assert!(rpg::take_item(&pool, G, A, "potion", 2).await.unwrap());
    assert_eq!(rpg::count(&pool, G, A, "potion").await.unwrap(), 0);
    assert!(rpg::items(&pool, G, A).await.unwrap().is_empty());

    // Swapping gear moves the old piece back into the bag.
    rpg::add_item(&pool, G, A, "iron_sword", 1).await.unwrap();
    assert!(
        !rpg::swap_gear(&pool, G, A, "steel_saber", Some("rusty_blade"))
            .await
            .unwrap()
    );
    assert!(
        rpg::swap_gear(&pool, G, A, "iron_sword", Some("rusty_blade"))
            .await
            .unwrap()
    );
    assert_eq!(
        rpg::items(&pool, G, A).await.unwrap(),
        vec![("rusty_blade".to_string(), 1)]
    );

    // Buying needs the coins; selling pays them back.
    assert!(
        rpg::buy(&pool, G, A, "potion", 2, 80)
            .await
            .unwrap()
            .is_none()
    );
    members::add_balance(&pool, G, A, 100).await.unwrap();
    assert_eq!(
        rpg::buy(&pool, G, A, "potion", 2, 80).await.unwrap(),
        Some(20)
    );
    assert_eq!(rpg::count(&pool, G, A, "potion").await.unwrap(), 2);
    assert!(
        rpg::sell(&pool, G, A, "potion", 3, 30)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        rpg::sell(&pool, G, A, "potion", 2, 20).await.unwrap(),
        Some(40)
    );
    assert_eq!(members::get(&pool, G, A).await.unwrap().balance, 40);

    // The leaderboard sorts by level, then XP.
    assert!(
        rpg::create(&pool, G, B, "rogue", 120, 12, 2000, &[])
            .await
            .unwrap()
    );
    let top = rpg::top(&pool, G, 10).await.unwrap();
    assert_eq!(top[0].0, A.get() as i64);
    assert_eq!(top[1], (B.get() as i64, "rogue".to_string(), 1, 0));

    // Retiring deletes the character and its bag.
    assert!(rpg::delete(&pool, G, A).await.unwrap());
    assert!(!rpg::delete(&pool, G, A).await.unwrap());
    assert!(rpg::items(&pool, G, A).await.unwrap().is_empty());
}

#[tokio::test]
async fn held_stakes() {
    let pool = test_pool().await;
    let balance = |user| {
        let pool = pool.clone();
        async move { members::get(&pool, G, user).await.unwrap().balance }
    };
    members::add_balance(&pool, G, A, 100).await.unwrap();

    // Holding takes from the wallet, and only what's there.
    let a1 = stakes::hold(&pool, G, A, 60, 1).await.unwrap().unwrap();
    assert_eq!(balance(A).await, 40);
    assert_eq!(stakes::hold(&pool, G, A, 60, 1).await.unwrap(), None);
    assert_eq!(stakes::hold(&pool, G, A, 0, 1).await.unwrap(), None);
    assert_eq!(stakes::hold(&pool, G, B, 50, 1).await.unwrap(), None);
    assert_eq!(balance(A).await, 40);
    members::add_balance(&pool, G, B, 50).await.unwrap();
    let b1 = stakes::hold(&pool, G, B, 50, 1).await.unwrap().unwrap();
    assert_eq!(balance(B).await, 0);

    // Settling pays the winner once, and only once.
    assert!(
        stakes::settle(&pool, G, &[a1, b1], &[(A, 110)])
            .await
            .unwrap()
    );
    assert_eq!((balance(A).await, balance(B).await), (150, 0));
    assert!(
        !stakes::settle(&pool, G, &[a1, b1], &[(A, 110)])
            .await
            .unwrap()
    );
    assert_eq!(balance(A).await, 150);

    // Refunds give stakes back once.
    let a2 = stakes::hold(&pool, G, A, 30, 1).await.unwrap().unwrap();
    assert_eq!(stakes::refund(&pool, &[a2]).await.unwrap(), 30);
    assert_eq!(stakes::refund(&pool, &[a2]).await.unwrap(), 0);
    assert_eq!(balance(A).await, 150);

    // A game whose stake was already refunded can't also pay out, and the
    // failed settle leaves its other stakes held.
    let a3 = stakes::hold(&pool, G, A, 10, 1).await.unwrap().unwrap();
    let a4 = stakes::hold(&pool, G, A, 10, 1).await.unwrap().unwrap();
    stakes::refund(&pool, &[a3]).await.unwrap();
    assert!(
        !stakes::settle(&pool, G, &[a3, a4], &[(A, 20)])
            .await
            .unwrap()
    );
    assert_eq!(balance(A).await, 140);

    // Startup returns everything still held.
    members::add_balance(&pool, G, B, 5).await.unwrap();
    stakes::hold(&pool, G, B, 5, 1).await.unwrap().unwrap();
    assert_eq!(stakes::refund_all(&pool).await.unwrap(), (2, 15));
    assert_eq!((balance(A).await, balance(B).await), (150, 5));
    assert_eq!(stakes::refund_all(&pool).await.unwrap(), (0, 0));
}
