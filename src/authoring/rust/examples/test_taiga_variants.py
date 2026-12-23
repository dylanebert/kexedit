import unittest

from taiga_variants import LANES, variant


def region(start, end, quantity, value):
    return dict(start=start, end=end, quantity=quantity, values=[value] * (end - start))


def guide(entry, length):
    lanes = {lane: [region(0, 2, lane, 0), region(2, length, lane + 'Rate', entry)]
             for lane in LANES}
    lanes['speed'] = [region(0, length, 'speedMps', entry)]
    return dict(initial={'speed': entry}, constants={'mass': 1}, length=length, lanes=lanes)


class VariantTest(unittest.TestCase):
    def test_one_fit_keeps_each_guides_downstream(self):
        a, b = guide(2, 4), guide(2.5, 5)
        fitted = guide(2, 4)
        for i, lane in enumerate(LANES):
            fitted['lanes'][lane][:1] = [region(0, 1, lane, i+1), region(1, 2, lane, -i-1)]
        for source in (a, b):
            result = variant(fitted, source, 2)
            for field in ('initial', 'constants', 'length'):
                self.assertEqual(result[field], source[field])
            self.assertEqual(result['lanes']['speed'], source['lanes']['speed'])
            for lane in LANES:
                self.assertEqual(result['lanes'][lane][:2], fitted['lanes'][lane][:2])
                self.assertEqual(result['lanes'][lane][2:], source['lanes'][lane][1:])
                self.assertEqual(source['lanes'][lane][0]['values'], [0, 0])

    def test_refuses_a_split_through_brake_entry(self):
        with self.assertRaises(AssertionError):
            variant(guide(2, 4), guide(2.5, 5), 1)


if __name__ == '__main__':
    unittest.main()
