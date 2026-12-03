-- Pi signs in through the per-provider connectors only, so nothing reads the
-- saved Pi login any more. An agent that chose it becomes Automatic, and a
-- cost plan that named it has no connector left to belong to. Runs keep the
-- name they started with: that is history.
delete from connectors where provider = 'pi';
update agents set connector = null where connector = 'pi';
delete from cost_plans where connector_id = 'pi';
