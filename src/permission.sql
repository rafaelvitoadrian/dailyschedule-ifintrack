SELECT u.id::bigint FROM public.users u
JOIN public.useraccountpermissionprofile up ON up.user_id=u.id
JOIN public.permissionprofile_userrole pr ON pr.profile_id=up.profile_id
JOIN public.permissionprofile pp ON pp.id=up.profile_id
 AND (pp.deactivation_date IS NULL OR pp.deactivation_date>(now() AT TIME ZONE 'Asia/Jakarta')::date)
JOIN public.userrole r ON r.id=pr.role_id AND r.activation_status='Active'
JOIN public.userrolefunction rf ON rf.role_id=pr.role_id
JOIN public.security_function f ON f.id=rf.function_id
WHERE u.email=$1 AND u.ident_master IS NULL AND u.ident_activationtype=1 AND u.ident_revisionstate=1
 AND lower(f.function_name)='dailyschedule' AND rf.accesslevel_id >= $2::bigint AND u.session_version::text=$3
LIMIT 1
