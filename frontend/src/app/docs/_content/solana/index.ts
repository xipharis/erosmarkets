// CP14: the Solana build's docs (`@/app/docs/_content`, solana-aliases.json). The chain-neutral pages and sections are
// the shared ones in `../`; every section that names an EVM concept (Kuru, UMA, EVM wallets, approvals, blocks, gas,
// contracts) is replaced here, and the Solana-only pages are added. A patch naming a page or section that no longer
// exists fails the build, so the two sets cannot drift apart silently.
import { introduction, gettingStarted } from "../start";
import { trading } from "../trading";
import { risk } from "../risk";
import { lifecycle } from "../lifecycle";
import { reference } from "../reference";
import type { DocGroup, DocPage, DocSection } from "../kit";
import * as s from "./sections";
import { contractsPage, feesPage, glossaryTerms, faqExtra, resolutionLayers, spotPage, walletsPage } from "./pages";

type Patch = { summary?: string; sections?: Record<string, DocSection["body"]>; titles?: Record<string, string>; append?: DocSection[] };

function patch(group: DocGroup, patches: Record<string, Patch | DocPage>, insertAfter?: { slug: string; page: DocPage }): DocGroup {
  for (const slug of Object.keys(patches)) if (!group.pages.some((p) => p.slug === slug)) throw new Error(`docs patch: no page "${slug}" in ${group.title}`);
  const pages = group.pages.flatMap((page) => {
    const p = patches[page.slug];
    let out: DocPage = page;
    if (p && "slug" in p) out = p;
    else if (p) {
      for (const id of [...Object.keys(p.sections ?? {}), ...Object.keys(p.titles ?? {})])
        if (!page.sections.some((x) => x.id === id)) throw new Error(`docs patch: no section "${page.slug}#${id}"`);
      out = { ...page, summary: p.summary ?? page.summary,
        sections: [...page.sections.map((x) => ({ ...x, title: p.titles?.[x.id] ?? x.title, body: p.sections?.[x.id] ?? x.body })), ...(p.append ?? [])] };
    }
    return insertAfter?.slug === page.slug ? [out, insertAfter.page] : [out];
  });
  if (insertAfter && !group.pages.some((p) => p.slug === insertAfter.slug)) throw new Error(`docs patch: no page "${insertAfter.slug}"`);
  return { ...group, pages };
}

const solanaGroups: DocGroup[] = [
  patch(introduction, {
    "": { summary: "Eros Markets is a protocol for leveraged long and short exposure to real-world event outcomes, built on Solana with a fully on-chain order book.",
      sections: { introduction: s.introduction, design: s.design, "market-types": s.marketTypes, architecture: s.architecture, testnet: s.testnet } },
  }),
  patch(gettingStarted, {
    "quick-start": { sections: { prerequisites: s.prerequisites, "log-in": s.logIn, "get-gas": s.getSol, "get-tusdc": s.getTusdc, trade: s.placeOrder },
      titles: { "get-gas": "2. Obtain devnet SOL" } },
    wallets: walletsPage,
  }, { slug: "wallets", page: feesPage }),
  patch(trading, {
    terminal: { sections: { header: s.terminalHeader, book: s.terminalBook, tabs: s.terminalTabs, block: s.slotConsistency }, titles: { block: "Slot consistency" } },
    orders: { sections: { preview: s.orderPreview, max: s.orderMax, leverage: s.orderLeverage, expiry: s.orderExpiry, rejections: s.orderRejections } },
    collateral: { sections: { funding: s.collateralFunding, releasable: s.collateralReleasable } },
    protection: { sections: { monitoring: s.protectionMonitoring } },
    spot: spotPage,
  }),
  patch(risk, {
    liquidation: { sections: { routes: s.liquidationRoutes } },
    pricing: { sections: { prices: s.priceTypes } },
  }),
  patch(lifecycle, {
    lifecycle: { sections: { rationale: s.lifecycleRationale } },
    resolution: { summary: "How outcomes are proposed, disputed and finalized by the oracle program and the Eros optimistic venue.",
      sections: { layers: resolutionLayers } },
  }),
  patch(reference, {
    units: { sections: { formatting: s.displayConventions } },
    contracts: contractsPage,
    glossary: { sections: { terms: glossaryTerms } },
    faq: { sections: { gas: s.faqSol, rejected: s.faqRejected }, titles: { gas: "Insufficient SOL" }, append: faqExtra },
  }),
];

export const DOC_GROUPS = solanaGroups;
/** Reading order: the sidebar order, which also drives previous / next links. */
export const DOC_PAGES = DOC_GROUPS.flatMap((g) => g.pages.map((p) => ({ ...p, group: g.title })));
export const docHref = (slug: string) => (slug ? `/docs/${slug}` : "/docs");
