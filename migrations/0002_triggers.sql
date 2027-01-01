ALTER TABLE services ADD COLUMN auto_generate boolean NOT NULL DEFAULT false;
ALTER TABLE actions ADD COLUMN trigger_name text, ADD COLUMN non_transactional boolean NOT NULL DEFAULT false;
ALTER TABLE events ADD COLUMN application_event text, ADD COLUMN hidden boolean NOT NULL DEFAULT false,
 ADD COLUMN custom_timeout integer CHECK(custom_timeout BETWEEN 1 AND 86400);
-- Snapshot the trigger settings. An edit of tomorrow's definition cannot change a live attempt.
CREATE FUNCTION snapshot_trigger() RETURNS trigger LANGUAGE plpgsql SET search_path=dailyschedule AS $$
BEGIN
 IF NEW.repeat_of IS NULL THEN
  SELECT rule->>'applicationEvent',coalesce((rule->>'hidden')::boolean,false),(rule->>'timeout')::integer
   INTO STRICT NEW.application_event,NEW.hidden,NEW.custom_timeout FROM definitions WHERE id=NEW.definition;
 ELSE
  SELECT application_event,hidden,custom_timeout INTO STRICT NEW.application_event,NEW.hidden,NEW.custom_timeout
   FROM events WHERE id=NEW.repeat_of AND service=NEW.service;
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER snapshot BEFORE INSERT ON events FOR EACH ROW EXECUTE FUNCTION snapshot_trigger();
CREATE OR REPLACE VIEW details AS
 SELECT e.id,e.definition,e.service,e.day,e.name,e.action,e.parameters,e.due,e.executed,e.status,
 e.locked,e.forced,e.manual,e.version,e.repeat_of,e.deadline,a.name AS action_name,a.bean,coalesce(e.custom_timeout,a.timeout) AS timeout,i.status AS instance_status,
 coalesce((SELECT jsonb_agg(jsonb_build_object('id',p.id,'name',p.name,'status',p.status) ORDER BY p.id)
 FROM dependencies d JOIN events p ON p.id=d.prerequisite WHERE d.event=e.id),'[]') AS deps,
 e.application_event,e.hidden,a.trigger_name,a.non_transactional
 FROM events e JOIN actions a ON e.action=a.id JOIN instances i USING(service,day);
