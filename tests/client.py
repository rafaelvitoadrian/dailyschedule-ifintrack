"""Only run against a disposable local stack with examples/fixture.json imported."""
import datetime
import json
import os
import time
import urllib.error
import urllib.parse
import urllib.request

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


