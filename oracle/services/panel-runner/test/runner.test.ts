// The panel policy's route pre-check (the Solana runner's workflow test runs the whole policy on a validator).
import { modelIdHash } from '@eros-oracle/oracle-sdk'
import { describe, expect, test } from 'bun:test'
import { calibratorHash, placeholderMaps } from '../src/calibration'
import { loadPrompts } from '../src/prompts'
import { type AIConfig, preRoute } from '../src/runner'

const MODELS = ['groq:openai/gpt-oss-120b@2026-10-03', 'nvidia:moonshotai/kimi-k3@2026-10-03', 'google:gemini-3.8-flash@2026-10-03']
const sports = loadPrompts().find((p) => p.category === 'sports')!

const AI: AIConfig = {
  modelIdHashes: MODELS.map(modelIdHash),
  promptHash: sports.promptHash,
  calibratorHash: calibratorHash(placeholderMaps(MODELS)),
  categoryId: sports.categoryId,
  highConfBps: 9100,
}

describe('preRoute', () => {
  test('early: three identical known labels each at or above highConfBps → EarlyReview', () => {
    expect(preRoute(1, [3, 3, 3], [9100, 9200, 9900], 0, AI, false)).toBe('EarlyReview')
    expect(preRoute(1, [1, 1, 1], [9100, 9099, 9900], 0, AI, false)).toBe('None')
    expect(preRoute(1, [4, 4, 4], [9900, 9900, 9900], 0, AI, false)).toBe('None') // NOT_YET is not known
    expect(preRoute(1, [1, 1, 1], [4900, 4900, 4900], 0, AI, false)).toBe('None') // the placeholder never reaches it
  })

  test('post-T: auto-propose only for a binary unanimous confident unflagged result in a validated category', () => {
    expect(preRoute(2, [1, 1, 1], [9500, 9500, 9500], 0, AI, true)).toBe('AutoPropose')
    expect(preRoute(2, [3, 3, 3], [9500, 9500, 9500], 0, AI, true)).toBe('Review') // INVALID is not auto-proposed
    expect(preRoute(2, [1, 1, 1], [9500, 9500, 9500], 1, AI, true)).toBe('Review')
    expect(preRoute(2, [1, 1, 1], [9500, 9500, 9500], 0, AI, false)).toBe('Review')
    expect(preRoute(2, [4, 4, 1], [0, 0, 0], 0, AI, true)).toBe('NotYet')
    expect(preRoute(2, [4, 1, 2], [0, 0, 0], 0, AI, true)).toBe('Review') // one NOT_YET is not a majority
  })
})
