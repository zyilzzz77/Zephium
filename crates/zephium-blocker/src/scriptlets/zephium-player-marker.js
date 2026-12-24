// Zephium's own scriptlet, run only from Zephium's built-in rules: puts a marker into YouTube's client user agent, which the player-request edits of uBlock Origin's quick fixes are keyed on. When the player holds or is refused a video, it asks once with each marker, waiting for every answer, then once with none, and then leaves the video alone. It only marks and reloads: what strips ads runs beside it and is never touched, marked or not.
function zephiumPlayerMarker(markers, hold, excuse, holdMs, premium, blockText, requested, holdEvent, busyText) {
    let listed;
    try {
        listed = JSON.parse(String(markers ?? ''));
    } catch (e) {
        return;
    }
    const names = [...new Set(Array.isArray(listed) ? listed : [])]
        .filter((name) => typeof name === 'string' && /^[A-Za-z0-9_-]{1,32}$/.test(name))
        .slice(0, 8);
    const pairs = (spec, operator) => String(spec ?? '').split('|').map((pair) => {
        const at = pair.indexOf(operator);
        return at > 0 ? [pair.slice(0, at), pair.slice(at + operator.length)] : undefined;
    });
    const held = pairs(hold, '=');
    const excused = String(excuse ?? '') === '' ? [] : pairs(excuse, '^=');
    const wait = Number(holdMs);
    const premiumAt = String(premium ?? '').indexOf('=');
    const blocked = String(blockText ?? '');
    const busy = String(busyText ?? '').split('|').filter((words) => words !== '');
    const tagAt = String(requested ?? '').indexOf('*=');
    const announced = String(holdEvent ?? '');
    if (names.length === 0 || held.includes(undefined) || excused.includes(undefined) || !Number.isFinite(wait) || wait < 0 || premiumAt <= 0 || tagAt <= 0 || !/^[A-Za-z]*$/.test(announced)) {
        return;
    }
    const tagPath = String(requested).slice(0, tagAt).split('.');
    const tag = String(requested).slice(tagAt + 2);
    const premiumPath = String(premium).slice(0, premiumAt).split('.');
    const premiumValue = String(premium).slice(premiumAt + 1);
    const platform = /^(Mozilla\/5\.0 \([^)]*)/;
    // Watching ends a minute after a video was last asked for: a hold that long is not one this can end.
    const WATCH_MS = 60000;
    // A navigation that never finished, as one given up, stops guarding the player after this long.
    const NAVIGATE_MS = 10000;
    // How long YouTube has to answer a reload. Until then nothing is judged, however slow the line.
    const ANSWER_MS = 7000;
    // The least time between two reloads.
    const SPACING_MS = 500;
    // Reloads per video: one with each marker and one with none, and never more than this many,
    // since YouTube allows a visitor only so many player requests an hour.
    const BUDGET = Math.min(names.length + 1, 5);
    const IDLE = 'IDLE';
    const AWAITING_RESPONSE = 'AWAITING_RESPONSE';
    const RETRY_COOLDOWN = 'RETRY_COOLDOWN';
    const FALLBACK_MARKERLESS = 'FALLBACK_MARKERLESS';
    const SUCCEEDED = 'SUCCEEDED';
    const EXCLUDED_CAPTCHA = 'EXCLUDED_CAPTCHA';
    const GAVE_UP = 'GAVE_UP';
    // The marker in use, by its place in `names`; below zero none is.
    let current = 0;
    // The one that last played, which the next video is asked for with.
    let proven = 0;
    // Whether a video on this page has really played: once one has, a hidden
    // page keeps playing the next, so a hold there is a real one.
    let played = false;
    // Off for good on a Premium page.
    let active = true;
    let config;
    let original;
    let written;
    const read = (root, path) => {
        let value = root;
        for (const key of path) {
            if (value === null || typeof value !== 'object') {
                return undefined;
            }
            value = value[key];
        }
        return value;
    };
    const isPremium = () => {
        try {
            return read(globalThis, premiumPath) === premiumValue;
        } catch (e) {
            return false;
        }
    };
    const client = () => {
        try {
            return config?.get?.('INNERTUBE_CONTEXT')?.client;
        } catch (e) {
            return undefined;
        }
    };
    const mark = () => {
        const target = client();
        if (target === null || typeof target !== 'object' || typeof target.userAgent !== 'string') {
            return;
        }
        if (target.userAgent !== written) {
            original = target.userAgent;
        }
        if (active && isPremium()) {
            active = false;
        }
        const marker = active && current >= 0 ? names[current] : '';
        written = marker === '' || !platform.test(original) ? original : original.replace(platform, (start) => `${start}; ${marker}`);
        target.userAgent = written;
    };
    const adopt = (value) => {
        config = value;
        if (value !== null && typeof value === 'object' && typeof value.set === 'function') {
            const set = value.set;
            value.set = function (...args) {
                const result = Reflect.apply(set, this, args);
                mark();
                return result;
            };
        }
        mark();
    };
    let stored = globalThis.ytcfg;
    if (stored !== undefined) {
        adopt(stored);
    }
    try {
        Object.defineProperty(globalThis, 'ytcfg', {
            configurable: true,
            enumerable: true,
            get: () => stored,
            set: (value) => {
                stored = value;
                adopt(value);
            },
        });
    } catch (e) {
        return;
    }

    // The video on the page now and what was tried for it. Another video, or
    // this one after another, starts anew with a whole budget.
    let visit;
    const begin = (id, base) => ({
        id,
        // Where the video was to start.
        base,
        began: Date.now(),
        state: IDLE,
        // The reload YouTube has not answered yet: its marker, when it was
        // asked, and what the player held before.
        flight: undefined,
        // The markers still to ask with; settled at the first failure.
        queue: undefined,
        attempts: 0,
        lastAt: undefined,
        fallback: false,
        // YouTube has said it can be played: whatever it says after a reload is about the request, not the video.
        playable: false,
        heldSince: undefined,
        hold: wait,
        hastened: false,
        // What became of the last request was told.
        told: false,
        notes: 0,
    });

    // Tells the browser what was tried, for its log: names and numbers of this
    // script's own, nothing of the page. No one need listen. The page can, so
    // the event does not name the browser.
    const note = (event, status) => {
        if (visit.notes >= 20) {
            return;
        }
        visit.notes += 1;
        try {
            document.dispatchEvent(new CustomEvent('player-marker', {
                detail: JSON.stringify({
                    event,
                    marker: current < 0 ? 'none' : names[current],
                    attempt: visit.attempts,
                    of: BUDGET,
                    status: ['OK', 'UNPLAYABLE', 'LOGIN_REQUIRED', 'TIMEOUT'].includes(status) ? status : 'ERROR',
                    elapsed_ms: Date.now() - visit.began,
                }),
            }));
        } catch (e) {}
    };
    const tell = (event, status) => {
        if (!visit.told) {
            visit.told = true;
            note(event, status);
        }
    };

    const edited = (response) => {
        const value = read(response, tagPath);
        return typeof value === 'string' && tag !== '' && value.includes(tag);
    };
    const holds = (stats) => stats !== null && typeof stats === 'object'
        && held.every(([key, value]) => stats[key] === value)
        && !excused.some(([key, prefix]) => typeof stats[key] === 'string' && stats[key].startsWith(prefix));
    // A captcha is for the person to answer, and asking again only makes more of them.
    const captchaShown = () => {
        try {
            const found = document.querySelector('#captcha, .g-recaptcha, #movie_player iframe[src*="recaptcha"], #player iframe[src*="recaptcha"], #error-screen iframe[src*="recaptcha"]');
            return found !== null && found !== undefined && found.getClientRects?.().length !== 0;
        } catch (e) {
            return false;
        }
    };
    // What an answer means: 'ok', 'refused' where another request may help,
    // 'captcha', or 'final' for a video that is private, removed, kept from
    // this country or for signed-in viewers, which no marker changes.
    const judge = (answer) => {
        if (answer.status === 'OK') {
            return 'ok';
        }
        let text;
        try {
            text = JSON.stringify(answer);
        } catch (e) {
            return 'final';
        }
        const accused = blocked !== '' && text.includes(blocked);
        if (/captcha/i.test(text) || (answer.status === 'LOGIN_REQUIRED' && accused) || captchaShown()) {
            return 'captcha';
        }
        if (visit.playable && visit.attempts > 0) {
            return 'refused';
        }
        return (answer.status === 'UNPLAYABLE' || answer.status === 'ERROR') && (accused || busy.some((words) => text.includes(words)))
            ? 'refused'
            : 'final';
    };
    // An unstarted player whose video was asked to play waits on a hold too,
    // as when a dialog stopped it and playback was asked for again.
    const trying = (player, state) => {
        if (state === 1 || state === 3) {
            return true;
        }
        try {
            return state === -1 && player.querySelector?.('video')?.paused === false;
        } catch (e) {
            return false;
        }
    };
    // A playlist's video is reloaded through the playlist, which keeps the
    // player's list and place; a mix, which the player holds no list for, and
    // any player that cannot, reload the video alone.
    const reload = (player, id, at) => {
        try {
            const list = player.getPlaylistId?.();
            const index = player.getPlaylistIndex?.();
            if (typeof list === 'string' && list !== '' && player.getPlaylist?.()?.[index] === id) {
                player.loadPlaylist({ list, index, startSeconds: at });
                return;
            }
        } catch (e) {}
        player.loadVideoById(id, at);
    };
    let timer;
    let since;
    let navigating;
    // The video the last navigation left.
    let leaving;
    const stop = () => {
        clearInterval(timer);
        timer = undefined;
    };
    const finish = (state, event, status) => {
        visit.state = state;
        visit.flight = undefined;
        if (event !== undefined) {
            note(event, status);
        }
        stop();
    };
    // Another video is asked for with the marker that last played, or the
    // first again where none did.
    const restore = () => {
        if (current !== proven) {
            current = proven;
            mark();
        }
    };
    // Asks YouTube for the video again. What it said before is remembered
    // first: the answer is whatever the player holds that is not that.
    const ask = (player, response, state, event, status) => {
        visit.attempts += 1;
        visit.told = false;
        visit.heldSince = undefined;
        visit.lastAt = Date.now();
        visit.state = state;
        since = visit.lastAt;
        visit.flight = { marker: current, at: visit.lastAt, before: response };
        mark();
        note(event, status);
        try {
            reload(player, visit.id, Math.max(0, Math.floor(visit.base)));
        } catch (e) {
            finish(GAVE_UP, 'gave_up', 'ERROR');
        }
    };
    // The last request failed: the next marker, then none, then nothing more.
    const advance = (player, response, status) => {
        if (captchaShown()) {
            finish(EXCLUDED_CAPTCHA, 'captcha_excluded', status);
            return;
        }
        if (visit.queue === undefined) {
            const first = Math.max(current, 0);
            // From the marker in use on; one whose request already failed is not asked with again.
            visit.queue = names.map((_, place) => (first + place) % names.length)
                .slice(current >= 0 && edited(response) ? 1 : 0)
                .slice(0, BUDGET - 1);
        }
        if (visit.queue.length === 0 && visit.fallback) {
            finish(GAVE_UP, 'gave_up', status);
            return;
        }
        if (visit.lastAt !== undefined && Date.now() - visit.lastAt < SPACING_MS) {
            visit.state = RETRY_COOLDOWN;
            return;
        }
        if (visit.queue.length > 0) {
            current = visit.queue.shift();
            ask(player, response, AWAITING_RESPONSE, 'marker_try', status);
            return;
        }
        visit.fallback = true;
        current = -1;
        ask(player, response, FALLBACK_MARKERLESS, 'fallback_markerless', status);
    };
    const sample = (signalled = false) => {
        const guarded = navigating !== undefined && Date.now() - navigating < NAVIGATE_MS;
        if (guarded && !signalled) {
            return;
        }
        if (Date.now() - since > WATCH_MS) {
            stop();
            return;
        }
        if (isPremium()) {
            active = false;
            mark();
            stop();
            return;
        }
        const player = document.getElementById('movie_player');
        if (!location.pathname.startsWith('/watch') || player === null) {
            return;
        }
        listen(player);
        let id;
        let now;
        let stats;
        let state;
        let response;
        try {
            id = player.getVideoData?.()?.video_id;
            now = Number(player.getCurrentTime?.() ?? 0);
            stats = player.getStatsForNerds?.();
            state = player.getPlayerState?.();
            response = player.getPlayerResponse?.();
        } catch (e) {
            return;
        }
        // The player's event names the next video's hold while a navigation
        // is still finishing; the video being left is still not reloaded.
        if (typeof id !== 'string' || id === '' || (guarded && (leaving === undefined || id === leaving))) {
            return;
        }
        if (visit === undefined || visit.id !== id) {
            visit = begin(id, now);
            restore();
        } else if (visit.base === undefined) {
            visit.base = now;
        }
        if (visit.state === GAVE_UP || visit.state === EXCLUDED_CAPTCHA) {
            stop();
            return;
        }
        // Only a player trying to play, on a page in view or one that has
        // played, can be held: a hidden page that never played may wait to
        // start with the same stats, and a paused player, or an unstarted one
        // whose video was not asked to play, never was.
        const { flight } = visit;
        if (document.visibilityState !== 'visible' && !played) {
            // Hidden while it loaded, the video may have started since.
            if (state !== 1 || response === flight?.before || response?.playabilityStatus?.status !== 'OK' || !(now - visit.base > 0.1) || holds(stats)) {
                visit.heldSince = undefined;
                return;
            }
            played = true;
        }
        if (flight !== undefined) {
            // The player drops what it held as it asks again, and a new
            // object is the answer; the old one, still there, says nothing.
            if (response === null || typeof response !== 'object' || response === flight.before) {
                if (Date.now() - flight.at >= ANSWER_MS) {
                    visit.flight = undefined;
                    tell('marker_timeout', 'TIMEOUT');
                    advance(player, response, 'TIMEOUT');
                }
                return;
            }
            visit.flight = undefined;
            // Where answers take long so does the video: its hold is given twice that.
            visit.hold = Math.max(wait, Math.min(4000, 2 * (Date.now() - flight.at)));
        }
        const answer = response?.playabilityStatus;
        if (answer === null || typeof answer !== 'object' || typeof answer.status !== 'string') {
            visit.heldSince = undefined;
            return;
        }
        const verdict = judge(answer);
        if (verdict === 'captcha') {
            finish(EXCLUDED_CAPTCHA, 'captcha_excluded', answer.status);
            return;
        }
        if (verdict === 'final') {
            tell('gave_up', answer.status);
            stop();
            return;
        }
        if (verdict === 'refused') {
            tell('marker_rejected', answer.status);
            advance(player, response, answer.status);
            return;
        }
        visit.playable = true;
        // A seek moves the time too; only a player no longer held has started.
        if (now - visit.base > 0.1 && !holds(stats)) {
            played ||= state === 1;
            if (visit.attempts > 0 || (current >= 0 && edited(response))) {
                tell('marker_ok', 'OK');
            }
            if (current >= 0) {
                proven = current;
            }
            visit.state = SUCCEEDED;
            visit.playable = false;
            stop();
            return;
        }
        // Asked for plainly, the video is YouTube's to start when it will.
        if (visit.fallback) {
            return;
        }
        if (!(trying(player, state) && holds(stats))) {
            visit.heldSince = undefined;
            return;
        }
        visit.heldSince ??= Date.now();
        if (signalled && !visit.hastened && (state === 1 || state === 3)) {
            visit.hastened = true;
        } else if (Date.now() - visit.heldSince < visit.hold) {
            return;
        }
        tell('marker_rejected', answer.status);
        advance(player, response, answer.status);
    };
    // Each player element gets the listener once its API is ready; YouTube
    // announces a hold as soon as the player exists, so it is looked for
    // often until found.
    const listened = new WeakSet();
    const listen = (player) => {
        if (announced === '' || listened.has(player)) {
            return true;
        }
        if (typeof player.getPlayerState !== 'function' || typeof player.addEventListener !== 'function') {
            return false;
        }
        listened.add(player);
        try {
            player.addEventListener(announced, () => {
                if (timer === undefined && navigating === undefined) {
                    watch();
                }
                if (active && timer !== undefined) {
                    sample(true);
                }
            });
        } catch (e) {}
        return true;
    };
    let finding;
    let findingSince;
    const watching = () => location.pathname.startsWith('/watch');
    const find = () => {
        const player = document.getElementById('movie_player');
        const elsewhere = !watching() && navigating === undefined;
        if ((player !== null && listen(player)) || elsewhere || Date.now() - findingSince > WATCH_MS) {
            clearInterval(finding);
            finding = undefined;
        }
    };
    // Only a watch page, or a navigation that may lead to one, has a player
    // to look for.
    const look = () => {
        if (announced === '' || finding !== undefined || (!watching() && navigating === undefined)) {
            return;
        }
        findingSince = Date.now();
        finding = setInterval(find, 50);
    };
    const watch = () => {
        navigating = undefined;
        if (!active) {
            return;
        }
        since = Date.now();
        if (visit !== undefined && visit.flight === undefined) {
            visit.heldSince = undefined;
            // Played before, it goes on from wherever it is now.
            if (visit.state === SUCCEEDED || visit.attempts === 0) {
                visit.base = undefined;
            }
            if (visit.state === SUCCEEDED) {
                visit.state = IDLE;
            }
        }
        look();
        if (timer === undefined) {
            timer = setInterval(() => sample(), 250);
        }
    };
    // A navigation's old player is not reloaded while the next video loads.
    document.addEventListener('yt-navigate-start', () => {
        navigating = Date.now();
        try {
            leaving = document.getElementById('movie_player')?.getVideoData?.()?.video_id;
        } catch (e) {
            leaving = undefined;
        }
        if (visit !== undefined) {
            visit.heldSince = undefined;
        }
        restore();
        look();
    });
    document.addEventListener('yt-navigate-finish', () => {
        // Only a navigation that started here: a page finishing its first load
        // is still on the same visit. One that ended elsewhere, or opened the
        // same video again, ends it, unless YouTube still owes an answer.
        if (visit !== undefined && visit.id === leaving) {
            if (!watching()) {
                visit = undefined;
            } else if (new URLSearchParams(location.search).get('v') === visit.id) {
                if (visit.flight === undefined) {
                    visit = undefined;
                } else {
                    current = visit.flight.marker;
                    mark();
                }
            }
        }
        leaving = undefined;
        watch();
    });
    // Playback asked for after watching ended, as after a long dialog, or
    // after a navigation that never finished.
    document.addEventListener('play', () => {
        navigating = undefined;
        if (timer === undefined) {
            watch();
        }
    }, true);
    document.addEventListener('visibilitychange', () => {
        if (document.visibilityState === 'visible') {
            watch();
        }
    });
    look();
    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', watch, { once: true });
    } else {
        watch();
    }
}
