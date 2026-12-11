-- Proposals nobody applied can no longer be applied: Lumi acts through the
-- person tools. They read as dismissed.
update lumi_messages set proposal_state = 'dismissed' where proposal_state = 'open';
