            let parentElement = this.parentElement;
            let parentReactive = null;
            return this.wrapper((parentElement) => [
            this.html(`e1`, "button", parentElement,
                { events: { click: [(event) => setN(double(n))] } },
                (parentElement) => [
                this.text('Nhân đôi: '),
                this.output(`e1o1`, parentElement, true, ["n"], (parentElement) => n)
                ]),
            this.text('\n')
            ]);
