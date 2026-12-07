/* Aperture dashboard. No build step and no dependencies: plain DOM, hash routes.
   Routes: #/ (your servers), #/g/<server id>/<section>. */
(function () {
  'use strict';

  var main = document.getElementById('main');
  var account = document.getElementById('account');
  var savebar = document.getElementById('savebar');
  var savebarText = document.getElementById('savebar-text');
  var saveButton = document.getElementById('save');
  var discardButton = document.getElementById('discard');
  var toasts = document.getElementById('toasts');

  var state = {
    me: null,
    guildId: null,
    guild: null,      // the server payload from /api/guilds/<id>
    section: 'overview',
    draft: {},        // unsaved setting changes, by key
    errors: {},       // field errors from the last save, by key
    cases: null,
    saving: false
  };
  var currentHash = location.hash;

  // ---------- helpers ----------

  function h(tag, props) {
    var el = document.createElement(tag);
    props = props || {};
    Object.keys(props).forEach(function (key) {
      var value = props[key];
      if (value == null || value === false) return;
      if (key === 'class') el.className = value;
      else if (key.slice(0, 2) === 'on') el.addEventListener(key.slice(2), value);
      else if (key === 'value' || key === 'checked' || key === 'disabled' || key === 'selected') el[key] = value;
      else el.setAttribute(key, value === true ? '' : value);
    });
    for (var i = 2; i < arguments.length; i++) append(el, arguments[i]);
    return el;
  }
  function append(el, kid) {
    if (kid == null || kid === false) return;
    if (Array.isArray(kid)) { kid.forEach(function (k) { append(el, k); }); return; }
    el.append(kid.nodeType ? kid : String(kid));
  }
  // Text where `backticks` become <code>. Never parses HTML.
  function rich(text) {
    return String(text).split('`').map(function (part, i) { return i % 2 ? h('code', null, part) : part; });
  }
  function num(n) { return Number(n || 0).toLocaleString('en-US'); }
  function plural(n, word) { return num(n) + ' ' + word + (n === 1 ? '' : 's'); }
  function initials(name) {
    return name.split(/\s+/).filter(Boolean).slice(0, 2).map(function (w) { return w[0]; }).join('').toUpperCase() || '?';
  }
  function icon(url, name, large) {
    return h('span', { class: 'icon' + (large ? ' icon--lg' : ''), 'aria-hidden': 'true' },
      url ? h('img', { src: url, alt: '', loading: 'lazy' }) : initials(name));
  }
  var rtf = window.Intl && Intl.RelativeTimeFormat ? new Intl.RelativeTimeFormat('en', { numeric: 'auto' }) : null;
  function ago(unix) {
    var secs = unix - Date.now() / 1000;
    var units = [['year', 31536000], ['month', 2592000], ['week', 604800], ['day', 86400], ['hour', 3600], ['minute', 60]];
    for (var i = 0; i < units.length; i++) {
      if (Math.abs(secs) >= units[i][1] && rtf) return rtf.format(Math.round(secs / units[i][1]), units[i][0]);
    }
    return 'just now';
  }
  function toast(text, bad) {
    var el = h('div', { class: 'toast' + (bad ? ' toast--bad' : '') }, text);
    toasts.append(el);
    setTimeout(function () { el.remove(); }, bad ? 7000 : 3500);
  }
  function setTitle(text) { document.title = text ? text + ' · Aperture dashboard' : 'Aperture dashboard'; }
  function render(node) {
    main.replaceChildren(node);
  }

  // ---------- API ----------

  function api(method, path, body) {
    var init = { method: method, credentials: 'same-origin', headers: { 'x-aperture': '1' } };
    if (body !== undefined) {
      init.headers['content-type'] = 'application/json';
      init.body = JSON.stringify(body);
    }
    return fetch('/api' + path, init).then(function (res) {
      return res.text().then(function (text) {
        var data = null;
        try { data = text ? JSON.parse(text) : null; } catch (e) { data = null; }
        if (res.status === 401) {
          state.me = null;
          showGate(data && data.error);
          throw new Error('signed out');
        }
        if (!res.ok) throw new Error((data && data.error) || 'Something went wrong (' + res.status + '). Try again.');
        return data;
      });
    }, function () {
      throw new Error('Couldn’t reach the dashboard. Check your connection and try again.');
    });
  }
  function fail(err) { if (err && err.message !== 'signed out') toast(err.message, true); }

  // ---------- account and sign-in ----------

  function showAccount() {
    if (!state.me) { account.replaceChildren(); return; }
    var user = state.me.user;
    account.replaceChildren(
      h('span', { class: 'who' }, h('img', { src: user.avatar, alt: '' }), h('span', null, user.name)),
      h('button', { class: 'act act--sm', type: 'button', onclick: signOut }, 'sign out')
    );
  }

  function signOut() {
    if (!confirmLeave()) return;
    fetch('/logout', { method: 'POST', credentials: 'same-origin', headers: { 'x-aperture': '1' } }).catch(function () {}).then(function () {
      state.me = null;
      state.draft = {};
      showGate();
      toast('Signed out.');
    });
  }

  var SIGNIN_NOTES = {
    cancelled: 'Sign-in was cancelled. Try again whenever you’re ready.',
    expired: 'That sign-in link expired. Start again.',
    failed: 'Discord didn’t let you sign in. Try again in a moment.'
  };

  function showGate(note) {
    state.me = null;
    showAccount();
    updateSavebar();
    setTitle('');
    var params = new URLSearchParams(location.search);
    var reason = params.get('signin');
    if (reason) history.replaceState(null, '', '/' + location.hash);
    var text = note && note !== 'Sign in to continue.' ? note : SIGNIN_NOTES[reason];
    render(h('section', { class: 'gate' },
      h('div', { class: 'gate__card' },
        h('p', { class: 'eyebrow' }, 'aperture / dashboard'),
        h('h1', null, 'Run your server from the browser.'),
        h('p', null, 'Sign in with Discord to change Aperture’s settings in servers where you have Manage Server. Changes apply instantly and are noted in your mod log.'),
        text ? h('p', { class: 'notice' + (reason === 'failed' ? ' notice--bad' : '') }, text) : null,
        h('a', { class: 'act act--primary', href: '/login' }, 'sign in with discord')
      )
    ));
  }

  // ---------- server list ----------

  function showServers() {
    state.guildId = null;
    state.guild = null;
    setTitle('Your servers');
    var guilds = state.me.guilds;
    var refresh = h('button', { class: 'act act--sm', type: 'button' }, 'refresh list');
    refresh.addEventListener('click', function () {
      refresh.disabled = true;
      api('POST', '/me/refresh').then(function (me) {
        state.me = me;
        showServers();
        toast('Server list updated.');
      }).catch(function (e) { refresh.disabled = false; fail(e); });
    });

    var list = guilds.length ? h('ul', { class: 'servers' }, guilds.map(function (g) {
      if (g.added) {
        return h('li', null, h('a', { class: 'server', href: '#/g/' + g.id },
          icon(g.icon, g.name),
          h('span', { class: 'server__name' }, g.name, h('span', { class: 'server__meta' }, 'manage settings →'))));
      }
      return h('li', null, h('a', { class: 'server server--absent', href: g.invite, target: '_blank', rel: 'noopener' },
        icon(g.icon, g.name),
        h('span', { class: 'server__name' }, g.name, h('span', { class: 'server__meta' }, 'add aperture ↗'))));
    })) : h('div', { class: 'empty' },
      h('p', null, 'No servers to show.'),
      h('p', { class: 'muted small' }, 'You’ll see servers here where you own the server or have Manage Server. Added Aperture somewhere new? Press refresh list.'));

    render(h('div', { class: 'page' },
      h('div', { class: 'page__head' },
        h('div', null,
          h('p', { class: 'eyebrow' }, 'signed in as ' + state.me.user.name),
          h('h1', { class: 'title' }, 'Your servers'),
          h('p', { class: 'lead' }, 'Servers where you can manage Aperture. Pick one to change its settings.')),
        refresh),
      list));
  }

  // ---------- settings model ----------

  var RAID = [
    { value: 0, label: 'Off', help: 'Raid protection is off.' },
    { value: 1, label: 'Alert', help: 'Staff are alerted in the mod log when a join spike is detected.' },
    { value: 2, label: 'Guard', help: 'Staff are alerted, and accounts younger than 7 days are kicked while a raid is active.' },
    { value: 3, label: 'Lockdown', help: 'Staff are alerted, everyone who joins during a raid is kicked, and accounts younger than a day are always kicked.' }
  ];
  var PLACEHOLDERS = 'Placeholders: `{user}` `{username}` `{server}` `{membercount}` `{date}` `{time}`';

  var SECTIONS = [
    { id: 'overview', name: 'Overview' },
    { id: 'logs', name: 'Logs', lead: 'Where Aperture reports what happens in your server.', fields: [
      { key: 'mod_log_channel', type: 'channel', label: 'Mod log', help: 'Moderation actions, automod removals, raid alerts and changes made here.' },
      { key: 'message_log_channel', type: 'channel', label: 'Message log', help: 'Deleted and edited messages.' },
      { key: 'member_log_channel', type: 'channel', label: 'Member log', help: 'Joins, leaves, nickname and role changes.' },
      { key: 'dm_on_action', type: 'toggle', label: 'DM members about actions', help: 'Members get a DM explaining a warning, timeout, kick or ban.' },
      { key: 'appeals_channel', type: 'channel', label: 'Ban appeals', help: 'Banned members get an Appeal button in their ban DM. Appeals arrive here with Accept and Deny buttons.' }
    ] },
    { id: 'moderation', name: 'Moderation', lead: 'Automod removes messages before staff have to.', fields: [
      { key: 'automod_invites', type: 'toggle', label: 'Block invite links', help: 'Removes invites to other Discord servers.' },
      { key: 'automod_links', type: 'toggle', label: 'Block all links', help: 'Removes any message with a link.' },
      { key: 'automod_spam', type: 'toggle', label: 'Block spam', help: 'Removes bursts of five messages within five seconds.' },
      { key: 'automod_max_mentions', type: 'number', label: 'Mention limit', min: 0, max: 50, unit: 'mentions', help: 'Removes messages mentioning more people or roles than this. 0 turns it off.' },
      { key: 'warn_expiry_days', type: 'number', label: 'Warnings expire after', min: 0, max: 3650, unit: 'days', help: 'Expired warnings stay in history but stop counting toward escalations. 0 means never.' }
    ], extras: ['blocked', 'escalations'] },
    { id: 'protection', name: 'Protection', lead: 'Keep raids and throwaway accounts out.', fields: [
      { key: 'raid_level', type: 'choice', label: 'Raid protection', options: RAID, help: 'What happens when ten or more people join within 15 seconds.' },
      { key: 'alt_age_days', type: 'number', label: 'Alt check', min: 0, max: 365, unit: 'days', help: 'Flags new members whose account is younger than this, with Kick and Ban buttons in the mod log. 0 turns it off.' },
      { key: 'verify_role', type: 'role', label: 'Verification role', help: 'What the Verify button gives. Post the button with `/verification setup`; clear this to turn verification off.', needsVerify: true },
      { key: 'verify_question', type: 'toggle', label: 'Math question', help: 'Ask a quick sum before verifying, to stop bots.' },
      { key: 'verify_min_age_days', type: 'number', label: 'Minimum account age', min: 0, max: 365, unit: 'days', help: 'Accounts younger than this can’t verify. 0 lets anyone through.' }
    ] },
    { id: 'members', name: 'Welcome & roles', lead: 'Greet people and give them a starting role.', fields: [
      { key: 'welcome_channel', type: 'channel', label: 'Welcome channel', help: 'Where new members are greeted. Off turns welcomes off.' },
      { key: 'welcome_message', type: 'textarea', label: 'Welcome message', max: 1000, placeholder: 'Welcome to **{server}**, {user}. You’re member #{membercount}.', help: PLACEHOLDERS },
      { key: 'goodbye_channel', type: 'channel', label: 'Goodbye channel', help: 'Where leaving members are noted. Off turns goodbyes off.' },
      { key: 'goodbye_message', type: 'textarea', label: 'Goodbye message', max: 1000, placeholder: '**{username}** left the server.', help: PLACEHOLDERS },
      { key: 'autorole', type: 'role', label: 'Auto-role', help: 'Given to everyone who joins.' }
    ] },
    { id: 'levels', name: 'Levels & economy', lead: 'Members earn points and coins for chatting.', fields: [
      { key: 'levelup_messages', type: 'toggle', label: 'Announce level-ups', help: 'Members still earn points, coins and roles when this is off.' },
      { key: 'levelup_channel', type: 'channel', label: 'Level-up channel', off: 'Where the member chatted', help: 'Post every level-up in one channel instead.' },
      { key: 'levelup_message', type: 'textarea', label: 'Level-up message', max: 500, placeholder: 'Reached **level {level}**', help: 'Adds `{level}` to the usual placeholders.' },
      { key: 'voice_points', type: 'toggle', label: 'Points in voice', help: 'Time in voice earns points, unless the member is deafened or in the AFK channel.' },
      { key: 'currency_name', type: 'text', label: 'Currency name', max: 20, placeholder: 'coins', help: 'What the server’s money is called, like coins, gems or credits.' }
    ], extras: ['levelRoles'] },
    { id: 'community', name: 'Community', lead: 'Starboard, suggestions and birthdays.', fields: [
      { key: 'starboard_channel', type: 'channel', label: 'Starboard', help: 'Where popular messages are reposted.' },
      { key: 'starboard_threshold', type: 'number', label: 'Reactions needed', min: 1, max: 100, unit: 'reactions' },
      { key: 'starboard_emoji', type: 'text', label: 'Starboard emoji', max: 100, placeholder: '⭐', help: 'A regular emoji, or a custom one as `<:name:id>`.' },
      { key: 'suggestions_channel', type: 'channel', label: 'Suggestions', help: '`/suggest` posts here with voting buttons and a thread.' },
      { key: 'birthday_channel', type: 'channel', label: 'Birthday announcements', help: 'Announced at midnight UTC. Members add theirs with `/birthday set`.' },
      { key: 'birthday_role', type: 'role', label: 'Birthday role', help: 'Given for the day.' }
    ] },
    { id: 'responses', name: 'Auto-responses', lead: 'Reply automatically when someone says a word or phrase.', extras: ['responders'] },
    { id: 'cases', name: 'Cases', lead: 'The latest moderation actions in this server.' }
  ];
  var FIELDS = {};
  SECTIONS.forEach(function (s) { (s.fields || []).forEach(function (f) { FIELDS[f.key] = f; }); });

  function saved(key) { return state.guild.settings[key]; }
  function value(key) { return key in state.draft ? state.draft[key] : saved(key); }
  function same(a, b) { return (a == null || a === '' ? null : a) === (b == null || b === '' ? null : b); }

  function setDraft(key, v) {
    if (same(v, saved(key))) delete state.draft[key]; else state.draft[key] = v;
    delete state.errors[key];
    var row = main.querySelector('[data-field="' + key + '"]');
    if (row) {
      row.classList.toggle('is-dirty', key in state.draft);
      var err = row.querySelector('.field__error');
      if (err) err.remove();
    }
    updateSavebar();
  }

  function dirtyCount() { return Object.keys(state.draft).length; }

  function updateSavebar() {
    var n = state.me && state.guild ? dirtyCount() : 0;
    savebar.hidden = n === 0;
    savebarText.textContent = n === 1 ? '1 unsaved change' : n + ' unsaved changes';
    saveButton.disabled = state.saving;
  }

  function confirmLeave() {
    if (!dirtyCount()) return true;
    if (!window.confirm('You have unsaved changes. Leave without saving?')) return false;
    state.draft = {};
    state.errors = {};
    updateSavebar();
    return true;
  }

  saveButton.addEventListener('click', save);
  discardButton.addEventListener('click', function () {
    state.draft = {};
    state.errors = {};
    updateSavebar();
    showSection();
  });
  window.addEventListener('beforeunload', function (e) {
    if (dirtyCount()) { e.preventDefault(); e.returnValue = ''; }
  });
  document.addEventListener('keydown', function (e) {
    if ((e.ctrlKey || e.metaKey) && e.key === 's' && dirtyCount()) { e.preventDefault(); save(); }
  });

  function save() {
    if (state.saving || !dirtyCount()) return;
    var changes = {};
    Object.keys(state.draft).forEach(function (key) {
      var v = state.draft[key];
      changes[key] = v === '' ? null : v;
    });
    state.saving = true;
    updateSavebar();
    saveButton.textContent = 'saving…';
    api('PATCH', '/guilds/' + state.guildId + '/settings', changes).then(function (guild) {
      state.guild = guild;
      state.draft = {};
      state.errors = {};
      toast('Saved. Changes apply right away.');
      showSection();
    }).catch(function (err) {
      if (err.message === 'signed out') return;
      // Point at the field the error names, when it names one.
      var hit = Object.keys(changes).find(function (key) {
        return FIELDS[key] && err.message.indexOf(FIELDS[key].label + ':') === 0;
      });
      if (hit) {
        var detail = err.message.slice(FIELDS[hit].label.length + 1).trim();
        state.errors[hit] = detail.charAt(0).toUpperCase() + detail.slice(1);
        var section = SECTIONS.find(function (s) { return (s.fields || []).indexOf(FIELDS[hit]) !== -1; });
        if (section && section.id !== state.section) location.hash = '#/g/' + state.guildId + '/' + section.id;
        else showSection();
      }
      toast(err.message, true);
    }).then(function () {
      state.saving = false;
      saveButton.textContent = 'save changes';
      updateSavebar();
    });
  }

  // ---------- field controls ----------

  function channelSelect(current, offLabel, onChange) {
    var groups = [];
    var byName = {};
    var found = false;
    state.guild.channels.forEach(function (c) {
      if (c.kind !== 'text') return;
      var name = c.category || 'No category';
      if (!byName[name]) { byName[name] = h('optgroup', { label: name }); groups.push(byName[name]); }
      if (c.id === current) found = true;
      byName[name].append(h('option', {
        value: c.id,
        selected: c.id === current,
        disabled: !c.postable && c.id !== current
      }, '#' + c.name + (c.postable ? '' : ' — no access')));
    });
    var select = h('select', { class: 'select', onchange: function () { onChange(select.value || null); } },
      h('option', { value: '', selected: !current }, offLabel || 'Off'),
      current && !found ? h('option', { value: current, selected: true }, 'Deleted channel') : null,
      groups);
    return select;
  }

  function roleSelect(current, onChange, disabled) {
    var found = false;
    var options = state.guild.roles.map(function (r) {
      if (r.id === current) found = true;
      return h('option', {
        value: r.id,
        selected: r.id === current,
        disabled: !!r.problem && r.id !== current,
        title: r.problem || null
      }, '@' + r.name + (r.problem && r.id !== current ? ' — can’t assign' : ''));
    });
    var select = h('select', { class: 'select', disabled: disabled, onchange: function () { onChange(select.value || null); } },
      h('option', { value: '', selected: !current }, 'Off'),
      current && !found ? h('option', { value: current, selected: true }, 'Deleted role') : null,
      options);
    return select;
  }

  function control(f) {
    var v = value(f.key);
    var onChange = function (next) { setDraft(f.key, next); };
    switch (f.type) {
      case 'channel':
        return channelSelect(v, f.off, onChange);
      case 'role': {
        var locked = f.needsVerify && !saved('verify_role') && !v;
        return roleSelect(v, onChange, locked);
      }
      case 'toggle': {
        var input = h('input', { type: 'checkbox', checked: !!v, role: 'switch', 'aria-label': f.label });
        var label = h('span', { class: 'switch__state' }, v ? 'On' : 'Off');
        input.addEventListener('change', function () {
          label.textContent = input.checked ? 'On' : 'Off';
          onChange(input.checked);
        });
        return h('label', { class: 'switch' }, label, input, h('span', { class: 'switch__track', 'aria-hidden': 'true' }));
      }
      case 'number': {
        var box = h('input', { class: 'input', type: 'number', inputmode: 'numeric', min: f.min, max: f.max, step: 1, value: String(v), 'aria-label': f.label });
        box.addEventListener('input', function () {
          var n = box.value === '' ? NaN : Number(box.value);
          if (Number.isInteger(n)) onChange(n);
        });
        box.addEventListener('blur', function () {
          var n = Math.round(Number(box.value));
          if (!Number.isFinite(n)) n = saved(f.key);
          n = Math.min(f.max, Math.max(f.min, n));
          box.value = String(n);
          onChange(n);
        });
        return f.unit ? h('div', { class: 'with-unit' }, box, h('p', { class: 'count' }, f.unit + ', ' + f.min + '–' + num(f.max))) : box;
      }
      case 'choice': {
        var select = h('select', { class: 'select', 'aria-label': f.label, onchange: function () { onChange(Number(select.value)); } },
          f.options.map(function (o) { return h('option', { value: String(o.value), selected: o.value === v }, o.label); }));
        return select;
      }
      case 'text':
      case 'textarea': {
        var area = h(f.type === 'text' ? 'input' : 'textarea', {
          class: f.type === 'text' ? 'input' : 'textarea',
          type: f.type === 'text' ? 'text' : null,
          maxlength: f.max, placeholder: f.placeholder, 'aria-label': f.label,
          value: v || ''
        });
        var count = h('p', { class: 'count' });
        var update = function () {
          var len = Array.from(area.value).length;
          count.textContent = len + ' / ' + f.max;
          count.classList.toggle('is-over', len > f.max);
        };
        update();
        area.addEventListener('input', function () { update(); onChange(area.value.trim() ? area.value : null); });
        return h('div', null, area, count);
      }
    }
    return null;
  }

  // Points the form control inside `node` at its visible label.
  function labelled(node, id) {
    var input = node.matches('input, select, textarea') ? node : node.querySelector('input, select, textarea');
    if (input) { input.removeAttribute('aria-label'); input.setAttribute('aria-labelledby', id); }
    return node;
  }

  function fieldRow(f) {
    var help = f.help;
    if (f.key === 'raid_level') help = RAID[Math.max(0, Math.min(3, value('raid_level')))].help;
    if (f.needsVerify && !saved('verify_role')) help = 'Verification is off. Post the Verify button with `/verification setup` first, then change its role here.';
    if ((f.type === 'role') && !state.guild.you.manage_roles) help = (help ? help + ' ' : '') + 'You need Manage Roles to change this.';
    var wide = f.type === 'textarea';
    var row = h('div', { class: 'field' + (wide ? ' field--wide' : '') + (f.key in state.draft ? ' is-dirty' : ''), 'data-field': f.key },
      h('div', null,
        h('p', { class: 'field__label', id: 'label-' + f.key }, f.label),
        help ? h('p', { class: 'field__help' }, rich(help)) : null),
      labelled(control(f), 'label-' + f.key),
      state.errors[f.key] ? h('p', { class: 'field__error' }, state.errors[f.key]) : null);
    if (f.key === 'raid_level') {
      row.querySelector('select').addEventListener('change', function () {
        row.querySelector('.field__help').textContent = RAID[Number(this.value)].help;
      });
    }
    return row;
  }

  // ---------- list editors ----------

  function listCall(method, path, body, done) {
    return api(method, '/guilds/' + state.guildId + path, body).then(function (guild) {
      state.guild = guild;
      if (done) toast(done);
      showSection();
    }).catch(fail);
  }

  function sectionHead(title, note) {
    return h('div', { class: 'section__head' }, h('h2', null, title), note ? h('p', null, note) : null);
  }

  function blockedWords() {
    var words = state.guild.blocked_words;
    var input = h('input', { class: 'input', type: 'text', maxlength: 100, placeholder: 'word or phrase', 'aria-label': 'Word or phrase to block' });
    var form = h('form', { class: 'adder', onsubmit: function (e) {
      e.preventDefault();
      if (!input.value.trim()) return;
      listCall('POST', '/blocked-words', { word: input.value }, 'Blocked.');
    } }, input, h('button', { class: 'act act--sm', type: 'submit' }, 'block'));
    return h('section', { class: 'section' },
      sectionHead('Blocked words', words.length ? plural(words.length, 'word') : 'none yet'),
      h('p', { class: 'lead small' }, 'Single words only match whole words. Phrases match anywhere.'),
      words.length ? h('ul', { class: 'chips' }, words.map(function (w) {
        return h('li', { class: 'chip' }, w, h('button', {
          type: 'button', 'aria-label': 'Unblock ' + w, title: 'Unblock',
          onclick: function () { listCall('DELETE', '/blocked-words', { word: w }, 'Unblocked.'); }
        }, '×'));
      })) : null,
      form);
  }

  function escalations() {
    var rules = state.guild.escalations;
    var warnings = h('input', { class: 'input', type: 'number', min: 1, max: 50, placeholder: 'warnings', 'aria-label': 'Number of warnings' });
    var duration = h('input', { class: 'input', type: 'text', maxlength: 20, placeholder: 'duration, e.g. 1h or 7d', 'aria-label': 'Duration' });
    var action = h('select', { class: 'select', 'aria-label': 'Action', onchange: function () {
      duration.disabled = action.value === 'kick';
      duration.placeholder = action.value === 'ban' ? 'duration, empty is permanent' : 'duration, e.g. 1h or 7d';
    } }, h('option', { value: 'timeout' }, 'timeout'), h('option', { value: 'kick' }, 'kick'), h('option', { value: 'ban' }, 'ban'));
    var form = h('form', { class: 'adder', onsubmit: function (e) {
      e.preventDefault();
      listCall('PUT', '/escalations', {
        warnings: Number(warnings.value), action: action.value, duration: duration.disabled ? null : duration.value || null
      }, 'Escalation saved.');
    } }, warnings, action, duration, h('button', { class: 'act act--sm', type: 'submit' }, 'add rule'));
    return h('section', { class: 'section' },
      sectionHead('Escalations', 'when /warn reaches a count'),
      rules.length ? h('div', { class: 'table-wrap' }, h('table', { class: 'table' },
        h('thead', null, h('tr', null, h('th', null, 'Warnings'), h('th', null, 'Action'), h('th', null, 'Duration'), h('th', null, h('span', { class: 'sr-only' }, 'Remove')))),
        h('tbody', null, rules.map(function (r) {
          return h('tr', null,
            h('td', null, plural(r.warnings, 'warning')),
            h('td', null, h('span', { class: 'badge badge--' + r.action }, r.label)),
            h('td', null, r.duration || (r.action === 'ban' ? 'permanent' : '—')),
            h('td', null, h('button', { class: 'act act--sm act--danger', type: 'button', onclick: function () {
              listCall('DELETE', '/escalations', { warnings: r.warnings }, 'Rule removed.');
            } }, 'remove')));
        })))) : h('p', { class: 'lead small' }, 'No rules yet. Members are only warned.'),
      form);
  }

  function roleName(id) {
    var r = state.guild.roles.find(function (x) { return x.id === id; });
    return r ? r : { name: 'deleted role', colour: null };
  }

  // Inline style attributes are blocked by the page's security policy; CSSOM is fine.
  function swatch(colour) {
    var el = h('span', { class: 'swatch', 'aria-hidden': 'true' });
    if (colour) el.style.background = colour;
    return el;
  }

  function levelRoles() {
    var rewards = state.guild.level_roles;
    var level = h('input', { class: 'input', type: 'number', min: 1, max: 500, placeholder: 'level', 'aria-label': 'Level' });
    var chosen = null;
    var role = roleSelect(null, function (v) { chosen = v; }, !state.guild.you.manage_roles);
    role.firstChild.textContent = 'pick a role';
    var form = h('form', { class: 'adder', onsubmit: function (e) {
      e.preventDefault();
      listCall('PUT', '/level-roles', { level: Number(level.value), role: chosen }, 'Reward saved.');
    } }, level, role, h('button', { class: 'act act--sm', type: 'submit', disabled: !state.guild.you.manage_roles }, 'add reward'));
    return h('section', { class: 'section' },
      sectionHead('Level rewards', rewards.length ? plural(rewards.length, 'reward') : 'none yet'),
      rewards.length ? h('div', { class: 'table-wrap' }, h('table', { class: 'table' },
        h('thead', null, h('tr', null, h('th', null, 'Level'), h('th', null, 'Role'), h('th', null, h('span', { class: 'sr-only' }, 'Remove')))),
        h('tbody', null, rewards.map(function (r) {
          var info = roleName(r.role);
          return h('tr', null,
            h('td', null, 'level ' + r.level),
            h('td', null, swatch(info.colour), '@' + info.name),
            h('td', null, h('button', { class: 'act act--sm act--danger', type: 'button', onclick: function () {
              listCall('DELETE', '/level-roles', { level: r.level }, 'Reward removed.');
            } }, 'remove')));
        })))) : h('p', { class: 'lead small' }, 'Give members a role when they reach a level.'),
      form);
  }

  var MODES = { contains: 'contains', exact: 'is exactly', starts: 'starts with' };

  function responders() {
    var list = state.guild.autoresponders;
    var templates = state.guild.templates;
    var trigger = h('input', { class: 'input', type: 'text', maxlength: 100, placeholder: 'trigger word or phrase', 'aria-label': 'Trigger' });
    var mode = h('select', { class: 'select', 'aria-label': 'How the trigger has to appear' },
      Object.keys(MODES).map(function (m) { return h('option', { value: m }, 'message ' + MODES[m]); }));
    var response = h('textarea', { class: 'textarea wide', maxlength: 2000, placeholder: 'reply text — placeholders like {user} work', 'aria-label': 'Response' });
    var template = templates.length ? h('select', { class: 'select', 'aria-label': 'Or a saved message', onchange: function () {
      response.disabled = !!template.value;
    } }, h('option', { value: '' }, 'or reply with a saved message…'), templates.map(function (t) { return h('option', { value: t }, t); })) : null;
    var form = h('form', { class: 'adder adder--stack', onsubmit: function (e) {
      e.preventDefault();
      var useTemplate = template && template.value;
      listCall('PUT', '/autoresponders', {
        trigger: trigger.value, mode: mode.value,
        response: useTemplate ? null : response.value, template: useTemplate || null
      }, 'Auto-response saved.');
    } }, trigger, mode, template, response, h('div', { class: 'wide' }, h('button', { class: 'act act--sm', type: 'submit' }, 'save auto-response')));

    function edit(r) {
      trigger.value = r.trigger;
      mode.value = r.mode;
      response.value = r.response || '';
      if (template) { template.value = r.template || ''; response.disabled = !!r.template; }
      trigger.focus();
    }

    return h('section', { class: 'section' },
      sectionHead('Auto-responses', list.length ? plural(list.length, 'trigger') : 'none yet'),
      list.length ? h('div', { class: 'table-wrap' }, h('table', { class: 'table' },
        h('thead', null, h('tr', null, h('th', null, 'Trigger'), h('th', null, 'Match'), h('th', null, 'Reply'), h('th', null, h('span', { class: 'sr-only' }, 'Actions')))),
        h('tbody', null, list.map(function (r) {
          return h('tr', null,
            h('td', { class: 'clip' }, r.trigger),
            h('td', null, MODES[r.mode] || r.mode),
            h('td', { class: 'clip muted' }, r.template ? 'saved message: ' + r.template : r.response),
            h('td', null,
              h('button', { class: 'act act--sm', type: 'button', onclick: function () { edit(r); } }, 'edit'),
              h('button', { class: 'act act--sm act--danger', type: 'button', onclick: function () {
                listCall('DELETE', '/autoresponders', { trigger: r.trigger }, 'Auto-response removed.');
              } }, 'remove')));
        })))) : null,
      h('p', { class: 'lead small' }, rich('Saving a trigger that already exists replaces it. Saved messages come from `/message create`.')),
      form);
  }

  var EXTRAS = { blocked: blockedWords, escalations: escalations, levelRoles: levelRoles, responders: responders };

  // ---------- overview and cases ----------

  function channelName(id) {
    var c = state.guild.channels.find(function (x) { return x.id === id; });
    return c ? '#' + c.name : 'deleted channel';
  }

  function overview() {
    var g = state.guild, s = g.settings;
    var automod = [s.automod_invites, s.automod_links, s.automod_spam, s.automod_max_mentions > 0, g.blocked_words.length > 0].filter(Boolean).length;
    function mod(name, section, on, text) {
      return h('a', { class: 'module', href: '#/g/' + g.guild.id + '/' + section },
        h('span', { class: 'module__name' }, name),
        h('span', { class: 'state' + (on ? ' state--on' : '') }, text || (on ? 'on' : 'off')));
    }
    function ch(id) { return id ? channelName(id) : null; }
    var modules = [
      mod('Mod log', 'logs', !!s.mod_log_channel, ch(s.mod_log_channel)),
      mod('Message log', 'logs', !!s.message_log_channel, ch(s.message_log_channel)),
      mod('Automod', 'moderation', automod > 0, automod ? plural(automod, 'rule') : null),
      mod('Escalations', 'moderation', g.escalations.length > 0, g.escalations.length ? plural(g.escalations.length, 'rule') : null),
      mod('Raid protection', 'protection', s.raid_level > 0, RAID[s.raid_level] ? RAID[s.raid_level].label.toLowerCase() : null),
      mod('Verification', 'protection', !!s.verify_role),
      mod('Welcome', 'members', !!s.welcome_channel, ch(s.welcome_channel)),
      mod('Auto-role', 'members', !!s.autorole, s.autorole ? '@' + roleName(s.autorole).name : null),
      mod('Level-ups', 'levels', s.levelup_messages),
      mod('Starboard', 'community', !!s.starboard_channel, ch(s.starboard_channel)),
      mod('Suggestions', 'community', !!s.suggestions_channel, ch(s.suggestions_channel)),
      mod('Birthdays', 'community', !!s.birthday_channel),
      mod('Auto-responses', 'responses', g.autoresponders.length > 0, g.autoresponders.length ? String(g.autoresponders.length) : null)
    ];
    var top = g.stats.top;
    return [
      h('dl', { class: 'stats' },
        h('div', { class: 'stat' }, h('dt', null, 'Members'), h('dd', null, num(g.guild.members))),
        h('div', { class: 'stat' }, h('dt', null, 'Cases'), h('dd', null, num(g.stats.cases))),
        h('div', { class: 'stat' }, h('dt', null, 'Cases this week'), h('dd', null, num(g.stats.cases_week))),
        h('div', { class: 'stat' }, h('dt', null, 'Features on'), h('dd', null, modules.filter(function (m) { return m.querySelector('.state--on'); }).length + ' / ' + modules.length))),
      h('section', { class: 'section' }, sectionHead('Features', 'select one to change it'), h('div', { class: 'modules' }, modules),
        h('p', { class: 'lead small' }, rich('Tickets (' + (g.status.tickets ? 'set up' : 'off') + ') and temp voice (' + (g.status.tempvoice ? 'on' : 'off') + ') create channels, so they’re set up in Discord with `/tickets setup` and `/tempvoice setup`.'))),
      h('section', { class: 'section' }, sectionHead('Most active', 'by points'),
        top.length ? h('ol', null, top.map(function (m, i) {
          return h('li', { class: 'rank' },
            h('span', { class: 'rank__n' }, i + 1),
            h('span', { class: 'person' }, h('img', { src: m.avatar, alt: '' }), m.name || 'Member ' + m.id),
            h('span', { class: 'muted' }, 'level ' + m.level + ' · ' + num(m.points) + ' pts'));
        })) : h('p', { class: 'lead small' }, 'Nobody has earned points yet.'))
    ];
  }

  function casesView() {
    var wrap = h('div', null, h('p', { class: 'lead small' }, 'Loading cases…'));
    api('GET', '/guilds/' + state.guildId + '/cases').then(function (data) {
      if (state.section !== 'cases') return;
      var cases = data.cases;
      if (!cases.length) { wrap.replaceChildren(h('p', { class: 'lead small' }, 'No cases yet.')); return; }
      function who(p) { return h('span', { class: 'person' }, h('img', { src: p.avatar, alt: '' }), p.name || 'Member ' + p.id); }
      wrap.replaceChildren(h('div', { class: 'table-wrap' }, h('table', { class: 'table' },
        h('thead', null, h('tr', null, h('th', null, 'Case'), h('th', null, 'Action'), h('th', null, 'Member'), h('th', null, 'Moderator'), h('th', null, 'Reason'), h('th', null, 'When'))),
        h('tbody', null, cases.map(function (c) {
          return h('tr', null,
            h('td', null, '#' + c.id),
            h('td', null, h('span', { class: 'badge badge--' + c.action }, c.label), c.duration ? h('span', { class: 'muted' }, ' ' + c.duration) : null),
            h('td', null, who(c.user)),
            h('td', null, who(c.moderator)),
            h('td', { class: 'clip muted' }, c.reason || 'No reason given'),
            h('td', { title: new Date(c.created_at * 1000).toLocaleString() }, ago(c.created_at)));
        }))
      )), h('p', { class: 'lead small' }, rich('The latest 50. See any member’s full history with `/history`.')));
    }).catch(function (e) {
      wrap.replaceChildren(h('p', { class: 'notice notice--bad' }, e.message));
    });
    return wrap;
  }

  // ---------- server page ----------

  function showSection() {
    var g = state.guild;
    var section = SECTIONS.find(function (s) { return s.id === state.section; }) || SECTIONS[0];
    setTitle(section.id === 'overview' ? g.guild.name : section.name + ' · ' + g.guild.name);

    var nav = h('nav', { class: 'nav', 'aria-label': 'Settings sections' }, SECTIONS.map(function (s) {
      return h('a', { href: '#/g/' + g.guild.id + '/' + s.id, 'aria-current': s.id === section.id ? 'page' : null }, s.name);
    }));
    var body;
    if (section.id === 'overview') body = overview();
    else if (section.id === 'cases') body = casesView();
    else {
      body = [];
      if (section.fields) body.push(h('section', { class: 'section' }, h('div', null, section.fields.map(fieldRow))));
      (section.extras || []).forEach(function (x) { body.push(EXTRAS[x]()); });
    }

    render(h('div', { class: 'page' },
      h('div', { class: 'layout' },
        h('aside', { class: 'side' },
          h('div', { class: 'side__guild' }, icon(g.guild.icon, g.guild.name, true),
            h('div', null, h('strong', null, g.guild.name), h('span', { class: 'muted small' }, plural(g.guild.members, 'member')))),
          nav,
          h('a', { class: 'act act--sm side__back', href: '#/' }, 'all servers')),
        h('div', null,
          h('div', { class: 'page__head' }, h('div', null,
            h('p', { class: 'eyebrow' }, g.guild.name),
            h('h1', { class: 'title' }, section.name),
            section.lead ? h('p', { class: 'lead' }, section.lead) : null)),
          body))));
    updateSavebar();
  }

  function showGuild(id, section) {
    state.section = section || 'overview';
    if (state.guild && state.guildId === id) { showSection(); return; }
    state.guildId = id;
    state.guild = null;
    state.draft = {};
    state.errors = {};
    updateSavebar();
    render(h('div', { class: 'loading', role: 'status' }, 'Loading server…'));
    api('GET', '/guilds/' + id).then(function (guild) {
      if (state.guildId !== id) return;
      state.guild = guild;
      showSection();
    }).catch(function (err) {
      if (err.message === 'signed out') return;
      state.guildId = null;
      setTitle('');
      render(h('div', { class: 'page' }, h('div', { class: 'empty' },
        h('p', null, err.message),
        h('p', null, h('a', { class: 'act act--sm', href: '#/' }, 'back to your servers')))));
    });
  }

  // ---------- routing ----------

  function route() {
    if (!state.me) return;
    var parts = location.hash.replace(/^#\/?/, '').split('/');
    if (parts[0] === 'g' && /^\d{5,25}$/.test(parts[1] || '')) showGuild(parts[1], parts[2]);
    else showServers();
    main.focus({ preventScroll: true });
    window.scrollTo(0, 0);
  }

  window.addEventListener('hashchange', function () {
    var next = location.hash;
    var leavingGuild = state.guildId && next.indexOf('#/g/' + state.guildId) !== 0;
    if (leavingGuild && !confirmLeave()) {
      history.replaceState(null, '', currentHash || '#/');
      return;
    }
    currentHash = next;
    route();
  });

  api('GET', '/me').then(function (me) {
    state.me = me;
    showAccount();
    route();
  }).catch(function (err) {
    if (err.message !== 'signed out') {
      render(h('div', { class: 'gate' }, h('div', { class: 'gate__card' },
        h('h1', null, 'The dashboard isn’t answering.'),
        h('p', null, err.message))));
    }
  });
})();
