-- psql -v runtime=ds_runtime -v ON_ERROR_STOP=1 -f scripts/grants.sql
-- Run as an owner with grant rights, after migrating both services.
BEGIN;
GRANT USAGE ON SCHEMA public, dailyschedule TO :"runtime";
GRANT SELECT(id,email,ident_master,ident_activationtype,ident_revisionstate,session_version) ON public.users TO :"runtime";
GRANT SELECT ON public.useraccountpermissionprofile, public.permissionprofile_userrole,
 public.permissionprofile, public.userrole, public.userrolefunction, public.security_function TO :"runtime";
GRANT SELECT ON ALL TABLES IN SCHEMA dailyschedule TO :"runtime";
GRANT USAGE ON ALL SEQUENCES IN SCHEMA dailyschedule TO :"runtime";
GRANT UPDATE(id) ON dailyschedule.services TO :"runtime";
GRANT INSERT, UPDATE ON dailyschedule.events,dailyschedule.instances,dailyschedule.definitions,dailyschedule.attempts TO :"runtime";
GRANT INSERT, UPDATE, DELETE ON dailyschedule.dependencies TO :"runtime";
GRANT INSERT ON dailyschedule.settlement_pairs,dailyschedule.audit,dailyschedule.requests,dailyschedule.log_effects TO :"runtime";
COMMIT;
