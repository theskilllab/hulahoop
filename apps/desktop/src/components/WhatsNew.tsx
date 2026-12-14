import { useEffect } from "react";
import { installUpdate, useOfferedNotes, useUpdateState, type UpdateState } from "../appUpdate";
import { installedNotes } from "../releaseNotes";
import { useOutdated, useOutdatedScreens } from "../serverAge";
import { closeWhatsNew, openInstalledNotes, startWhatsNew, useWhatsNew } from "../whatsNew";
import { MarkdownView } from "./prose";
import { updateLine } from "./UpdateBanner";
import { WhatsNewDialog } from "./WhatsNewDialog";

const MENU_ID = "whatsnew";

/**
 * The "What's new" dialog, mounted once beside the app so the menu item works
 * on every screen. It shows the offered release before an update and the
 * installed one after; the banner, the line after updating and the menu only
 * open it through the store.
 */
export function WhatsNew() {
  const { shown, installed } = useWhatsNew();
  const offerNotes = useOfferedNotes();
  const hasNotes = offerNotes !== null || (installed !== null && installedNotes(installed) !== null);
  useEffect(() => void startWhatsNew(), []);
  // The notes' renderer is part of the lazy editor; it loads once there are notes to show, so they open without a blank frame.
  useEffect(() => {
    if (hasNotes) void MarkdownView.preload().catch(() => undefined);
  }, [hasNotes]);
  useEffect(() => {
    const onMenu = (event: Event) => {
      if ((event as CustomEvent<unknown>).detail === MENU_ID) openInstalledNotes();
    };
    window.addEventListener("hulahoop:menu", onMenu);
    return () => window.removeEventListener("hulahoop:menu", onMenu);
  }, []);
  if (shown === "offer") return <OfferNotes />;
  if (shown !== "installed" || installed === null) return null;
  const notes = installedNotes(installed);
  if (notes === null) return null;
  return <WhatsNewDialog version={installed} notes={notes} footer={<CloseButton />} onClose={closeWhatsNew} />;
}

/** The offered release's notes, with the banner's own install button; it closes when the offer goes. */
function OfferNotes() {
  const state = useUpdateState();
  const notes = useOfferedNotes();
  const outdated = useOutdated();
  const screens = useOutdatedScreens();
  const gone = state.kind === "none" || notes === null;
  useEffect(() => {
    if (gone) closeWhatsNew();
  }, [gone]);
  if (state.kind === "none" || notes === null) return null;
  const { text, install } = updateLine(state, outdated ? screens : null);
  const footer = (
    <>
      {install && (
        <button type="button" className="primary" onClick={() => void installUpdate()}>
          {install}
        </button>
      )}
      <CloseButton />
    </>
  );
  return (
    <WhatsNewDialog
      version={state.version}
      notes={notes}
      note={isPlainOffer(state, outdated) ? null : text}
      footer={footer}
      onClose={closeWhatsNew}
    />
  );
}

/** A plain offer says only "Version … is available.", which the dialog's title already says. */
function isPlainOffer(state: Exclude<UpdateState, { kind: "none" }>, outdated: boolean): boolean {
  return state.kind === "available" && !state.serverLacks && state.blocked === null && !outdated;
}

function CloseButton() {
  return (
    <button type="button" className="ghost" onClick={closeWhatsNew}>
      Close
    </button>
  );
}
