"""Dispatch contract tests using only synthetic data and a loopback receiver."""
import json
import sys
from pathlib import Path

actions = json.loads(Path(__file__).with_name('actions.json').read_text())
assert len(actions) == 42

if sys.argv[1:] == ['fixture']:
    catalog = []
    definitions = []
    for i, bean in enumerate(actions, 201):
        action = dict(id=i, name=bean, bean=bean, timeout=180)
        if bean == 'GenerateCaEventsAction':
            action['triggerName'] = 'GenerateCaEvents'
        catalog.append(action)
        definitions.append(dict(id=2000+i, service=92, action=i, name=bean,
                                rule=dict(start='2025-01-01', time='08:00:00', manual=True, frequency='DAILY')))
    print(json.dumps(dict(service=92, name='Disposable dispatch', actions=catalog,
                          definitions=definitions, generate=['2025-06-11'], operatingDay='2025-06-11')))
    sys.exit()

from client import call, claim, detail, dispatch, trigger, wait

rows = call('/event/scheduled?_batch=60&_maxItems=100&_business_service=92&_scheduleday=20250611')
ids = [int(row.split('\t')[0]) for row in rows.splitlines()[1:]]
assert len(ids) == len(actions)
for event in ids:
    trigger(event)

seen = set()
for _ in ids:
    packet = claim()
    event = packet['id']
    bean = packet['eventAction']['beanName']
    assert event in ids and bean not in seen
    seen.add(bean)
    assert detail(event)['status'] == 'IN_PROGRESS'
    envelope = packet['triggerMessage']
    assert envelope['scheduledEventId'] == event and envelope['actionCode'] == actions[bean]
    if bean == 'GenerateCaEventsAction':
        assert envelope['type'] == 'ScheduledEventTriggerMsg'
        assert envelope['trigger'] == 'GenerateCaEvents' and envelope['operatingDate'] == '2025-06-11'
    else:
        assert envelope['type'] == 'EventExecutionTriggerMsg'
        assert envelope['beanName'] == bean and envelope['messageHeader']['bmi'] == f'scheduledevent-{event}'
    result = '/internal/result/' + packet['attemptId']
    ack = {'ok': True}
    if bean == 'StartOfDay':
        command = packet['command']
        assert command['count'] == 101
        path = command['path']
        call(path, expected=401)
        page = call(path, auth=dispatch)
        assert page == call(path, auth=dispatch) and len(page['items']) == 100
        last = call(path+'?after='+str(page['next']), auth=dispatch)
        assert len(last['items']) == 1 and last['next'] is None
        pairs = page['items']+last['items']
        assert len(set(p['messageId'] for p in pairs)) == 101
        refs = {p['firstLeg']['attributes']['instructionReference'] for p in pairs}
        assert refs == {'TEST-'+str(i) for i in range(1,104) if i not in (2,3)}
        for pair in pairs:
            a,b = [pair[k]['attributes'] for k in ('firstLeg','secondLeg')]
            assert a['volume'] == b['volume'] == 9007199254740993
            assert (a['identSecuritiesAccount'], b['identSecuritiesAccount']) == (1,72)
            assert (a['paymentDirection'], b['paymentDirection']) == ('CREDIT','DEBIT')
            assert a['tradeDate'] == b['tradeDate'] == '2026-01-01'
        call(result, dict(ok=True, processed=100), auth=dispatch, expected=409)
        ack['processed'] = len(pairs)
    elif bean == 'RunSettlementBatch':
        assert packet['command'] == dict(type='CreateBatchNotificationMsg', scheduledEventId=event,
            settleOneNodeIndividually=False, bypassOptionalProcessInitiationChecks=False,
            optimizationStepGroups=['BASIC'], splitBatchIntoAdequateTransactions=False)
    elif bean == 'DownTime':
        assert packet['command']['type'] == 'OperatingDateMsg'
        assert packet['command']['operatingDate'] == envelope['scheduledTime'][:10]
    else:
        # A mock acknowledgement only tests the adapter contract.
        assert 'command' not in packet
    call(result, ack, auth=dispatch, expected=204)
    wait(event, 'DONE')
    if bean == 'StartOfDay':
        call(path, auth=dispatch, expected=404)
assert seen == actions.keys()
print('OK 42 dispatch contracts, including 3 account producers and 101 synthetic pairs')
