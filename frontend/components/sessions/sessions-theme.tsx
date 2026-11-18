'use client';

/**
 * Session Flight Deck visual language.
 *
 * A mission-control instrument panel: hairline 1px rules, tabular mono
 * numerals, one amber accent plus semantic green/red/blue, dense 11–12px
 * type. No floating cards, no big marketing heading. Space Grotesk and
 * Unbounded are loaded once in the sessions route; numerals use the mono
 * stack so columns line up.
 *
 * Styles are split by responsibility (base chrome / center instruments /
 * tables + Trace + responsive); order is load-bearing for overrides.
 */
import { DECK_THEME_BASE } from './deck-theme-base';
import { DECK_THEME_CENTER } from './deck-theme-center';
import { DECK_THEME_CHROME } from './deck-theme-chrome';

export const SESSIONS_CSS = [DECK_THEME_BASE, DECK_THEME_CENTER, DECK_THEME_CHROME].join('\n');

export function SessionsStyles() {
  return <style dangerouslySetInnerHTML={{ __html: SESSIONS_CSS }} />;
}
