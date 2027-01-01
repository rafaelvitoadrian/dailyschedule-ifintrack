"""Only run against a disposable local stack with examples/fixture.json imported."""
import datetime
import json
import os
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from concurrent.futures import ThreadPoolExecutor

assert os.environ.get('DS_DISPOSABLE_TEST') == 'yes'
origin = "http://127.0.0.1:" + os.getenv("DS_TEST_PORT", "19092")
account = "http://127.0.0.1:" + os.getenv("AKUN_TEST_PORT", "19091")
email, password = os.environ['POSTGRES_BOOTSTRAP_USER'].split('|', 1)
login = urllib.parse.urlencode(dict(email=email, password=password)).encode()
token = json.load(urllib.request.urlopen(account + '/api/v1/user/loginv2', login))['token']
dispatch = os.environ['DISPATCH_TOKEN']


def call(path, data=None, method=None, expected=200, auth=token, **headers):
    url = origin + ('' if path.startswith('/internal/') else '/dailyschedule') + path
    req = urllib.request.Request(url, None if data is None else json.dumps(data).encode(),
                                 {'Authorization': 'Bearer ' + auth, 'Content-Type': 'application/json', **headers},
                                 method=method)
    try:
        res = urllib.request.urlopen(req, timeout=10)
    except urllib.error.HTTPError as e:
        res = e
    body = res.read().decode()
    assert res.status == expected, (path, res.status, body[:180])
    if 'application/json' in res.headers.get('content-type', ''):
        return json.loads(body)
    return body


def detail(eid):
    return call('/scheduledEvent/' + str(eid))


def wait(eid, state):
    for _ in range(40):
        current = detail(eid)
        if current['status'] == state:
            return current
        time.sleep(.23)
    raise AssertionError((state, current))


def trigger(eid, force=False):
    return call('/scheduledEvent/triggerEvent' + ('/forcedRun' if force else ''), detail(eid))


def claim():
    for _ in range(20):
        packet = call('/internal/claim', {}, auth=dispatch)
        if packet:
            return packet
        time.sleep(.1)
    raise AssertionError("No pending dispatch")


def stamp(seconds):
    return (datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=seconds)).isoformat()


assert call('/ping') == 'pong'
call('/ping', auth='not-a-session', roles='ADMIN', user='admin', expected=401)
assert any(s['id'] == 91 for s in call('/business-services'))
assert len(call('/daily-schedule-event-actions')) >= 7
assert 'Main, log' in call('/event/ds?_batch=5&_maxItems=100')
call('/event/scheduled?_maxItems=10', expected=400)
call('/event/scheduled?_batch=1&_maxItems=0', expected=400)
call('/event/scheduled?_batch=2&_maxItems=7', expected=406, Accept='application/json')
query = '/event/scheduled?_batch=2&_maxItems=1000&_scheduleday=20250331&Istatus=AWAITING_TRIGGER,DONE&_business_service=91'
rows = call(query).splitlines()
assert len(rows) == 6 and 'Name=id;Type=4' in rows[0]
main, dep, failure, remote, expire = (int(r.split('\t')[0]) for r in rows[1:])
assert detail(dep)['dependencies'][0]['id'] == main
assert detail(9300)['status'] == 'DONE'
print("OK login, filters, historical import, details and descriptors")
definition = dict(id=901, businessService=91, eventAction=1, name="Main, log",
                  eventTrigger=dict(type='TIMED', startDay='2025-03-01', hour=9, minute=10, frequency='DAILY'))
call('/event', dict(definition, dependsOnEvents=[dict(eventDependency=902)]), 'PUT', 409)
call('/event', definition, 'PUT')
call('/admin/dependencies/' + str(main), dict(version=detail(main)['version'], dependencies=[dep]), 'PUT', 409)
next_day = call('/admin/schedule/next', dict(service=91, definition=901, day="2025-04-02"))
assert next_day['day'] == '2025-04-02'
for op in ('generate', 'regenerate', 'publish', 'delete'):
    call('/admin/schedule/' + op, dict(service=91, day="2099-03-18"))
print("OK definitions, cycles, generation and publication")
postpone = '/scheduledEvent/postponeEvents'
body = dict(detail(failure), scheduledTime=stamp(180))
call(postpone, [body, dict(id=9999999999)], 'PUT', 404)
assert detail(failure)['version'] == body['version']
call(postpone, [body], 'PUT')
trigger(dep)
wait(dep, 'PENDING_DEPENDENCIES')
trigger(dep, True)
wait(dep, 'DONE')
old = detail(main)
key = {'Idempotency-Key': str(uuid.uuid4())}
with ThreadPoolExecutor(max_workers=4) as pool:
    replies = list(pool.map(lambda _: call('/scheduledEvent/triggerEvent', old, **key), range(4)))
assert all(r == replies[0] for r in replies)
wait(main, 'DONE')
call('/scheduledEvent/triggerEvent', old, expected=409)
trigger(failure)
new = call('/scheduledEvent/repeat', dict(wait(failure, 'FAILED'), scheduledTime=stamp(1)))
assert new['repeatOf'] == failure
wait(new['id'], 'FAILED')
print("OK atomic postpone, dependencies, force, concurrency, repeat")
trigger(remote)
packet = claim()
assert packet['id'] == remote and packet['triggerName'] == 'Test'
result = '/internal/result/' + packet['attemptId']
call(result, {'ok': True}, auth=token, expected=401)
for _ in range(2):
    call(result, {'ok': True}, auth=dispatch, expected=204)
call(result, {'ok': False}, auth=dispatch, expected=409)
wait(remote, 'DONE')
trigger(expire)
packet = claim()
assert packet['id'] == expire
wait(expire, 'FAILED')
call('/internal/result/' + packet['attemptId'], {'ok': True}, auth=dispatch, expected=409)
call('/scheduledEvent/repeat', dict(detail(expire), scheduledTime=stamp(20)), expected=409)
print("OK dispatch, duplicate result, timeout and late callback")
urllib.request.urlopen(urllib.request.Request(account + '/api/v1/user/logout', b'', {'Authorization':'Bearer '+token}))
call('/ping', expected=401)
print("OK revoked login")
